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
should show live shaders or 3D scenes. Their frames come from a worker on the wall clock.

## Play and MCP latency

On macOS, replay Play in a real window against a **temporary copy** of the review
database. The script expects the `system` design and its Desktop frame.

```sh
SHEET_DATA_DIR=/path/to/temp-copy SHEET_SCENE_DESIGN=system \
  target/debug/sheet --scene editor --window-script scripts/play-window-smoke.json
```

The script selects Desktop by its canvas label, then enters and exits Play
twice. Rune prints `rune-script-done` when the replay completes. The window
should still be open in the editor.


Run the [local latency benchmark](LATENCY.md) to measure how fast saved edits reach browser Play.
On Apple M4, a native Play script with three linked frames, hover states, a form
and animation sampled 840 frames on a 120 Hz virtual clock at 1440 × 900 pt and
2× scale. During active Play, CPU p95 was 4.14 ms and p99 was 6.11 ms.
The headless run delivered 74.1 frames per wall-clock second with GPU completion
waits. It exercised typing into both form fields and restoring their values
after navigation.

## Crates

| Crate | What it does |
| --- | --- |
| `crates/sheet-model` | The web document (nodes, stylesheets, pages, frames) with the TS JSON shape; typed transactions with inverses; HTML/CSS export |
| `crates/sheet-css` | Our CSS engine: values (colours, lengths, `calc()`, gradients, shadows, transforms), selectors with specificity, the cascade with `!important`, custom properties and `var()`, media queries, a UA sheet, computed styles |
| `crates/sheet-layout` | CSS layout on Taffy: block, flex, grid, absolute, two-pass `calc()`, replaced elements, and an inline formatting context that turns text and inline elements into styled paragraphs |
| `crates/sheet-db` | The SQLite schema the TS server migrated; designs, versions, comments, assets; compare-and-swap saves; an idempotent transaction log |
| `crates/sheet-render` | Laid-out boxes painted as Rune elements (canvas, thumbnails, icon previews), and offscreen PNG/JPG captures of a page or node on the GPU |
| `crates/sheet-icons` | Hugeicons (6,990) and Lucide (2,100) as compressed data: search, the svg nodes an icon becomes, restyling |
| `crates/sheet-figma` | Figma clipboard, .fig files, and REST import into editable layers |
| `crates/sheet-3d` | glTF models and Gaussian splats, with cameras, lighting, and GPU rendering |
| `crates/sheet-shaders` | The 19 Paper shaders: params and uniforms, GLSL rewritten and translated to WGSL by naga, a GPU renderer and a live player thread |
| `crates/sheet-server` | MCP over Streamable HTTP on `127.0.0.1:4100` and over stdio (HTML, JSX and TSX in; HTML and React out, with Tailwind or CSS; selection and tree reads), agent sessions and presence, `/ready`, `/api/asset/:id` |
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

MCP is available over Streamable HTTP and stdio.

## Play, review, and canvas materials

- Select a top-level frame and use **Play** to try its CSS states and prototype
  interactions on the canvas. Choose **Browser** or **React** for a browser preview
  that refreshes as Sheet or an agent saves edits. Pick a preview size and use
  **Compare** to see the native capture alongside the browser at the same size.
  Press Escape to leave native Play.
- Press **C** to pin a review thread. Click a layer or a blank part of the canvas,
  or drag over a region. Use the Comments panel to reply, add markup, or assign
  threads to a connected agent. Assign several pins together when they belong
  in one draft. Use the per-thread before and after crops to review the whole
  proposal and apply the branch.
- Select a layer and choose a **Liquid Glass** preset in the Design inspector.
  Frost, refraction, depth, rim, and shadow are editable. Use **Copy SwiftUI** for
  an iOS 26 glass modifier. PNG and JPG use Rune's lens. HTML and React export
  the authored CSS with a blur and tint fallback. Put `--glass-group: merge`
  on a parent to join nearby sibling lenses with matching optics in the canvas.
- Upload or drop a GLB, self-contained glTF, PLY, SPLAT, or SPZ file onto the
  canvas. Set the camera and rotation in **3D scene**. You can orbit by dragging
  during native Play. Native Play loops the first supported glTF clip, including
  joint motion and morph weights. PNG and JPG include the first pose.
  PLY and SPZ use directional color through degree three where the file provides
  it. Gaussian layers reuse their GPU depth order while the camera holds still,
  and restore full detail when an orbit drag ends.
- CSS can animate a 3D layer through `--3d-orbit-x`, `--3d-orbit-y`, `--3d-distance`,
  and `--3d-fov`. Use unitless numbers for distances and angles in degrees.
  For interactive HTML or React output, serve the export and its adjacent
  `sheet-assets` directory over HTTP. The page loads pinned renderers from jsDelivr.

Backups of designs with large assets should include both `sheet.db` and the
adjacent `assets` directory.

### Native Liquid Glass verification

On Apple M4 with Metal, a 20-lens editor canvas panned at 97.5 completed frames
per second at 1× and 67.1 at 2× using two submissions in flight. When waiting for
GPU completion after every frame, p95 was 15.66 ms at 1× and 20.54 ms at 2×. These
offscreen tests measure CPU update, composition and GPU completion. They exclude
display presentation and pixel readback.

The native canvas and exported PNG differed by at most two levels per 8-bit
channel at 1× and 3×. Rune's pixel-positioned grain varies with the export crop.
For browser output, Chromium rendered the SVG refraction in HTML and React.
macOS WebKit used the CSS blur fallback, and the SwiftUI modifier compiled
for an iOS 26 deployment target.

```sh
cargo test --workspace --locked glass_canvas_png_equivalence -- --nocapture --test-threads=1
cargo test --workspace --locked glass_pan_benchmark -- --ignored --nocapture --test-threads=1
```

### Native 3D verification

The native renderer checks texture, skin and morph animation against public
Khronos GLBs. The PLY orbit test uses Innerscene's CC0 measuring tape and checks
that the scene changes on orbit and returns to the same pixels after reset.
[Khronos samples](https://github.com/KhronosGroup/glTF-Sample-Assets)
· [Measuring tape source](https://www.innerscene.com/tools/library/3d-parts/measuring-tape-ply-9c43edba)

```sh
sheet_3d_fixtures=$(mktemp -d)
sheet_gltf_rev=e124e8d8d7330a5372bc2b4d00d39a4a9d7997ea
for model in DamagedHelmet RiggedSimple AnimatedMorphCube; do
  curl -fsSL "https://raw.githubusercontent.com/KhronosGroup/glTF-Sample-Assets/$sheet_gltf_rev/Models/$model/glTF-Binary/$model.glb" \
    -o "$sheet_3d_fixtures/$model.glb"
done
curl -fsSL https://raw.githubusercontent.com/joltstudio/gaussian-splat-studio/81a38fa6c9a2a0a091f46cfaf569a6c4205dc865/public/projects/gsplat-measuring-tape.ply \
  -o "$sheet_3d_fixtures/measuring-tape.ply"
SHEET_TEST_GLTF="$sheet_3d_fixtures/DamagedHelmet.glb" \
SHEET_TEST_GLTF_SKIN="$sheet_3d_fixtures/RiggedSimple.glb" \
SHEET_TEST_GLTF_MORPH="$sheet_3d_fixtures/AnimatedMorphCube.glb" \
  cargo test --workspace --locked gltf_reference -- --ignored
SHEET_TEST_SPLAT="$sheet_3d_fixtures/measuring-tape.ply" \
  cargo test --workspace --locked public_splat_scene_orbits -- --ignored
cargo test --workspace --locked bench_two_million_splats -- --ignored --nocapture --test-threads=1
```

The synthetic benchmark renders a 512 × 320 offscreen image and waits through
GPU readback. On an Apple M4 with macOS 27.0, ten samples per case produced
medians of 30.45 ms for full-detail rendering with a cached depth order,
45.71 ms for full-detail rendering while orbiting, and 10.53 ms for orbiting at
the drag budget. The Sheet canvas reuses the last frame of a stationary scene
until its view or parameters change.

## Import from Figma or Paper

- **Figma selection.** Copy layers in Figma and paste in the Sheet canvas. For missing
  image fills, bring in the local file or import a Figma link.
- **Figma file.** Save a local `.fig` copy in Figma, then drop it on the Sheet canvas or
  choose **File → Import Figma File…**. Figma pages become Sheet pages.
- **Figma link.** Choose **File → Import Figma Link…** and paste a Figma design or layer
  URL. Enter a Figma personal access token with `file_content:read` scope, or leave
  the field empty if `FIGMA_TOKEN` is set. Sheet sends the token directly to Figma
  and uses it for that import. [Figma’s token setup](https://developers.figma.com/docs/rest-api/personal-access-tokens/)
- **Import destination.** From the design browser, File imports open a new design.
  With a design open, they add to the current design or draft.
- **Paper selection.** In Paper, select layers and choose **Copy as React CSS**. In
  Sheet, choose **Import from Paper** in Export or paste on the canvas. You can also
  open `.html`, `.jsx`, and `.tsx` files from the Export panel.

Connect your agent in **Settings → Agents**. Use `writeHtml` for work that used
Paper's `write_html`. Pass React code from Paper's `get_jsx` to `writeCode`, then
use `exportCode` when you need Sheet's React output. [Paper MCP tools](https://paper.design/docs/mcp)

Figma auto layout comes in as flex, text stays editable, and vector path geometry
comes in as SVG. The import report shows the layout count, any missing resources,
and approximations. Figma component definitions are also available in Sheet's library.
Instances stay linked when Sheet can reproduce their content and overrides. Other
instances become editable layers. Bound fill colors can use imported CSS modes
when a `.fig` file or Figma's Variables API includes their values.
The layer import is one undo step per file or selection.
The [Figma acceptance checks](crates/sheet-figma/ACCEPTANCE.md) cover a large source
file with images, editable auto layout, and reference geometry.

To run the clipboard compatibility tests against a frame and a component instance
copied from Figma, run these commands from `apps/native`. These fixtures come from Grida's
test corpus and stay outside the repo.

```sh
figma_fixture_dir=$(mktemp -d)
curl -fsSL https://raw.githubusercontent.com/gridaco/grida/10a4962da038357e6639a278ad182a7129dcfa4c/fixtures/test-fig/clipboard/frame-with-r-g-b-rect.clipboard.html \
  -o "$figma_fixture_dir/frame.html"
curl -fsSL https://raw.githubusercontent.com/gridaco/grida/10a4962da038357e6639a278ad182a7129dcfa4c/fixtures/test-fig/clipboard/component-component-instance-blue.clipboard.html \
  -o "$figma_fixture_dir/component.html"
SHEET_TEST_FIGMA_CLIPBOARD="$figma_fixture_dir/frame.html" \
SHEET_TEST_FIGMA_COMPONENT="$figma_fixture_dir/component.html" \
  cargo test -p sheet-figma figma_clipboard -- --ignored
```

The same corpus includes a Figma-authored `.fig` with a saved 400 × 125 thumbnail.
To compare Sheet's PNG export against it, run this from `apps/native` on a system
with a GPU. The check composites the reference on white to match Sheet's export,
counts pixels where any channel is off by more than eight levels, and allows up to
1% of the image to differ. The recorded result was 250 of 50,000 pixels (0.5%) on
this basic layout and fills fixture.

```sh
figma_fixture_dir=$(mktemp -d)
curl -fsSL https://media.githubusercontent.com/media/gridaco/grida/10a4962da038357e6639a278ad182a7129dcfa4c/fixtures/test-fig/L0/frame.fig \
  -o "$figma_fixture_dir/frame.fig"
unzip -p "$figma_fixture_dir/frame.fig" thumbnail.png > "$figma_fixture_dir/thumbnail.png"
SHEET_TEST_FIGMA_FILE="$figma_fixture_dir/frame.fig" \
SHEET_TEST_FIGMA_THUMBNAIL="$figma_fixture_dir/thumbnail.png" \
  cargo test -p sheet figma_frame_matches_its_saved_thumbnail -- --ignored --nocapture
```

