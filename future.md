# Sheet: the road past Paper

Working plan, December 2026. It covers four bets (Play, Liquid Glass, 3D, comments) and the
three gaps a Paper user named in public (Figma import, liquid glass, comments). The goal is
plain. Someone on Paper should be able to open Sheet, import their work, and have no reason to
renew.

Sections 1–11 record the original plan and acceptance criteria. The
[implementation status](#12-implementation-status) records what is in the checkout
and what remains to verify or extend.

---

## 1. Where we stand

### Public product comparison

| Area | Paper's public documentation | Sheet |
| --- | --- | --- |
| Agent editing | Local and remote MCP, account-based collaboration, and concurrent edits. [Paper MCP](https://paper.design/docs/mcp) · [Build log](https://paper.design/build-log) | Local MCP, typed transactions, and agent presence scoped to the design. |
| Figma and code import | Editable Figma clipboard paste, including SVGs and images, and code export. [Figma paste](https://paper.design/docs/paste/figma) | Clipboard, saved .fig and URL import. Local .fig opens offline and retains supported auto layout, assets, modes and linked instances. |
| Comments | In-file teammate and agent comments with filters and attachments. [Build log](https://paper.design/build-log) | Canvas, layer, text and region pins with markup, scoped context, batch assignments and draft approval. |
| Tokens | Named tokens in the app and MCP, with multiple theme modes on the published roadmap. [Paper tokens](https://paper.design/docs/tokens) | CSS custom properties and theme modes stored in the design. |
| Price | A free plan with weekly MCP limits and paid plans with higher limits. [Paper pricing](https://paper.design/pricing) | Open-source desktop app with local storage and no Sheet account or hosted MCP quota. |

The comparisons above use product documentation and local Sheet tests. A timed
side-by-side trial with the same files and tasks remains open.

The original feedback called for more editable Figma imports, Liquid Glass as a
design material, and comments that let an agent move from a precise instruction
to a reviewable edit. Play and 3D are additional ways to build and test those
designs in the same editable file.

### Hard constraints we keep

- The `Document` is the only writable source of truth. New features add node attributes,
  CSS properties or ops. They never add a second store for design content.
- No code-node escape hatch. HTML is interchange, not storage. This decides how Play and
  3D work (sections 3 and 6).
- Every mutation is a `Transaction` with an inverse. Glass params, 3D cameras, interactions
  and comment-driven fixes all go through it.
- The editor has no webview. Section 3 explains why Play does not break this.
- Exports stay one-way.
- No hosted services or Sheet accounts. Figma REST uses the person's token, supplied
  for import through the dialog or through `FIGMA_TOKEN`.

---

## 2. Shared foundations

Four of the five features need the same three pieces. Building them once, first, keeps each
feature small.

### 2.1 Live surfaces

Today shaders are a special case: a node with `data-shader` and `data-shader-params`
(`sheet-shaders/src/lib.rs`), frames from `player.rs`, painted by `sheet-render/src/paint.rs`
and captured offscreen by `capture.rs`.

Glass, 3D models and splats all need the same pipeline: a node whose pixels come from a GPU
pass instead of the box painter. Generalize it.

```rust
// sheet-render (new module live.rs)
pub enum LiveKind { Shader, Glass, Model, Splat }

pub trait LiveSurface {
    fn kind(&self) -> LiveKind;
    /// Parse this node's attributes into typed params. Bad params are a value, not a panic.
    fn parse(node: &Node) -> Result<Self, LiveParamError> where Self: Sized;
    /// Draw one frame at `t` into `target`, sized in device pixels.
    fn render(&mut self, gpu: &Gpu, t: f32, target: &TextureView, backdrop: Option<&TextureView>);
    /// True when the frame depends on time (animate) or on what is under it (glass).
    fn needs(&self) -> Needs; // { time: bool, backdrop: bool }
}
```

What it gives every feature:

- One frame scheduler. Offscreen nodes pause, visible ones run, thumbnails take one still.
- One capture path, so PNG and JPG exports include glass, models and splats with no extra
  work.
- One `--realtime` story for headless snapshots.
- A backdrop texture for anything with `needs().backdrop`. Glass needs this. So would a
  future `backdrop-filter: url()`.

Shaders move onto the trait first, with no visible change and their current tests passing.
That proves the refactor before anything new depends on it.

### 2.2 Big assets

The `asset` table stores images inline. A glTF can be 50 MB, a splat 200 MB, a `.fig` file
with images 500 MB.

- Store blobs above a threshold (say 8 MB) as content-addressed files next to the database
  (`assets/<sha256>`), with the row keeping hash, size, media type.
- Hard cap per asset (start at 1 GB) with an error that says the limit and how to shrink the
  file (for splats: "compress to .spz").
- `/api/asset/:id` streams from the file.
- A one-time migration leaves existing small assets where they are.

### 2.3 An interaction model in the document

Play, prototyping, glass press states and 3D camera moves all need "when X happens, do Y".
Sheet runs no JS, so interactions are data, stored on nodes and applied by ops.

```rust
// sheet-model (new interactions.rs)
pub struct Interaction { pub id: String, pub trigger: Trigger, pub action: Action }

pub enum Trigger { Click, HoverIn, HoverOut, Press, Release, Focus, Blur, KeyDown(Key), AfterDelay(Ms), ScrollInto }

pub enum Action {
    Navigate { frame: NodeId, transition: Transition },  // prototype flow
    Back,
    SetAttribute { target: NodeId, name: String, value: Option<String> },
    SetVariant { instance: NodeId, prop: String, value: String },
    ToggleClass { target: NodeId, class: String },
    SetVariableMode { mode: String },                    // dark mode switch
    PlayAnimation { target: NodeId, name: String },
    OpenUrl { url: Url },
    ScrollTo { target: NodeId },
}
```

- Stored as a typed field on the node (same JSON shape idea as components), not as
  `onclick` strings. `html.rs` keeps dropping script handlers.
- Ops: `interaction.add`, `interaction.update`, `interaction.remove`, each with an inverse.
- CSS already covers a lot: `:hover`, `:active`, `:focus`, `transition`, `@keyframes`. The
  interaction model covers only what CSS can't (navigation, state changes across nodes).
- Export: HTML gets a small generated runtime (under 3 KB, no dependencies) that reads
  `data-sheet-on-*` attributes. React export gets `useState` and handlers. This keeps
  exports honest: what plays in Sheet plays the same in the export.
- MCP: `setInteractions` tool so agents can wire flows ("make this button go to the
  checkout frame").

---

## 3. Play (top priority)

### What we want

Select a frame. A Play button sits above it on the canvas. Press it and the design runs: you
hover, click, type, scroll, watch transitions and keyframes, move between frames.

### The webview question

The editor has no webview, and the canvas stays that way. But "does this run in a real
browser" is a question only a browser answers. So Play has two engines, and we are explicit
about which one you are looking at.

**Tier 1: native Play, in the canvas.** Our own CSS engine, made interactive.

- Enter Play on a frame. The frame becomes live: pointer events hit-test laid-out boxes,
  `:hover` / `:active` / `:focus` / `:focus-visible` / `:checked` rules apply, transitions
  interpolate, `@keyframes` run, overflow regions scroll, `<input>` and `<textarea>` take
  text, interactions from 2.3 fire.
- `playback.rs` already computes a layer's inline styles at a moment for one animation or
  one transition. Play generalizes that to every node in the frame, driven by real input
  instead of a timeline.
- Nothing saves. Play state is a live overlay, the same rule as pointer previews. Leaving Play
  restores the document view exactly.
- Opens in under 100 ms because nothing is exported or spawned.
- Device frames (`device_preview.rs`) wrap it, so a phone design plays inside the phone.

**Tier 2: Play in browser.** True web fidelity, zero new dependencies.

- `sheet-server` serves `/api/play/:token` on the loopback port: the frame's portable HTML
  (`export.rs`, `portable_html`) plus the interaction runtime, assets through
  `/api/asset/:id`.
- The page holds a server-sent-events connection. When the document changes (agent writes,
  editor edits), it reloads the frame in place, keeping scroll position. Agents editing
  while you click around in the browser is a demo Paper can't do.
- React mode serves the React export in the same page, compiled ahead of time. We can't run
  a bundler without Node, so the generated React uses a small vendored React UMD build and
  plain `React.createElement` output (we already produce JSX; `exportCode` can emit the
  compiled form too). No JSX transform at runtime.
- Opens the default browser. Optional "Copy link" for opening on a phone on the same
  network, gated behind a setting that binds to the LAN address, off by default.

**Tier 3 (decide later): a Play window with the system webview.** A separate window using
WKWebView / WebView2 / WebKitGTK (through `wry` or Rune if it grows one), loading the Tier 2
URL. This keeps the browser experience inside Sheet. It is a separate process or window, not
part of the canvas, so the invariant holds. Only worth it if Tier 2 feels clunky in use.

### Fidelity check, built in

Any difference between Tier 1 and Tier 2 is a bug. We can't screenshot a browser without
shipping one, so start with a manual side-by-side: a "Compare" button opens Tier 2 next to
the canvas at the same size. Each visible difference becomes a `sheet-css` / `sheet-layout`
test case, and native Play converges on the browser over time.

### UX details

- The Play pill appears above the selected top-level frame: `▶ Play` · `Browser` · device menu.
  It follows the frame while panning, hides while dragging.
- Shortcut: `⌘↩` plays the selection, `Esc` stops. (Space stays pan.)
- While playing: a thin accent outline around the frame, the rest of the canvas dims to 60%,
  a small bar with Restart, Hotspots (flash clickable areas when you click a dead spot, like
  every prototyping tool), and Stop.
- Prototype flows: clicking a `Navigate` hotspot pans the camera to the target frame with the
  chosen transition (instant, dissolve, slide, push), staying in Play.
- Agents: `getPlayState` returns what is on screen in Play (current frame, hovered node), so
  an agent can say "in Play, the button's hover color is wrong" and fix it.

### Why this beats Paper

Paper has a canvas of real HTML in a browser, so it gets fidelity free but has to bolt on
interaction. We get interaction as data, exported identically, plus live reload in a real
browser while agents edit. And it works offline.

### Done when

- [ ] A frame with `:hover`, `transition`, `@keyframes`, a form and two linked frames plays
      in the canvas at 120 fps on an M1 with no visible stutter.
- [ ] The same frame in Tier 2 looks the same, and updates within 300 ms of an MCP write.
- [x] Interactions round-trip: document to HTML export to `html.rs` import gives the same
      interactions back.
- [x] Tests cover interaction operations and inverses, native Play hit-testing
      and state rules, and signed browser preview scope and expiry.

---

## 4. Liquid Glass on the canvas

### What we want

Put Apple-style Liquid Glass into designs: tab bars, floating buttons, sheets, toolbars,
cards over photos. It refracts and frosts what is behind it on the canvas, reacts to press
in Play, and exports as well as the web allows.

### What exists

`apps/sheet/src/lens.rs` already mounts `rune-fx` lenses for the app's own chrome, with
`frost`, `veil` and shade per role, rims and refraction. The canvas paints through
`sheet-render/src/paint.rs`, which supports `backdrop-filter: blur()` today
(`backdrop_blur` in `sheet-css/src/style.rs`).

### Model

Keep it web-native. Glass is CSS, stored like any other authored CSS, so agents write it the
way they write everything else.

```css
.tabbar {
  --glass: regular;            /* regular | clear | none */
  --glass-frost: 0.35;         /* 0 clear .. 1 frosted */
  --glass-refraction: 0.6;     /* edge bend strength */
  --glass-depth: 12px;         /* how far in from the edge the bend reaches */
  --glass-tint: rgb(255 255 255 / 0.12);
  --glass-rim: 0.5;            /* specular edge light */
  --glass-shadow: 0.4;
  border-radius: 999px;        /* the lens shape follows border-radius */
}
```

- `--glass` on a node makes it a live surface (2.1) with `needs().backdrop = true`.
- The lens shape comes from the box and its `border-radius`, so capsules, rounded rects and
  circles work with no extra params.
- Presets in the inspector and in MCP: Regular, Clear, Tinted, Dark, Frosted Card. Each is a
  set of these properties, so users can tweak after.
- Groups: sibling glass nodes inside a parent with `--glass-group: merge` blend into one
  surface when close, like SwiftUI's `GlassEffectContainer`. Phase 2.

### Rendering

- Paint the frame's content under the glass node into a backdrop texture, run the `rune-fx`
  lens with the node's params, composite. Paint order follows normal stacking, so glass
  over glass works (each sees the layers below it).
- Reuse the `LensParams` mapping from `lens.rs`, moved somewhere both the app and
  `sheet-render` can use it (a small module in `sheet-render`, since `sheet-render` can't
  import the app).
- Cost: one extra pass per glass node per frame. Cache when nothing under it moved.
- Platform: `rune-fx` runs on wgpu, so canvas glass works on macOS, Windows and Linux. The
  native `NSGlassEffectView` stays for window chrome only.

### Play

- Press: the lens swells slightly and the rim brightens, the same feel as our chrome knobs
  ("swell held knobs into liquid glass", commit `0317759`).
- Drag: glass over scrolling content refracts it live.

### Export

The web can't fully do this, so be honest per target.

| Target | Output |
| --- | --- |
| PNG / JPG | Exact. Captured through the live surface path. |
| HTML | Chromium: `backdrop-filter: url(#sheet-glass-N)` with a generated SVG `feDisplacementMap` filter, plus blur, saturate, inner highlight. Safari and Firefox: blur + saturate + rim gradient fallback. The CSS custom properties stay in the export so it is editable. |
| React | A `<LiquidGlass>` component in the export with the same props, same fallback logic. |
| SwiftUI snippet | `.glassEffect(.regular.tint(...).interactive(), in: .capsule)`. New, small, and the people asking for liquid glass are mostly designing iOS apps. |

### MCP

- `insertGlass` (preset, target, shape) and `styleGlass` (params), mirroring
  `insertShader` / `styleShader`.
- The skill (`skills/sheet-design-guide`) gets a "Liquid Glass" reference: when to use it,
  contrast rules (text on glass needs the veil), presets.

### Done when

- [ ] A tab bar over a photo looks right next to a real iOS 26 screenshot at 1x and 3x.
- [ ] PNG export matches the canvas pixel for pixel.
- [ ] HTML export in Chrome shows refraction; Safari shows the fallback without broken layout.
- [ ] 20 glass nodes on one frame hold 60 fps while panning.

---

## 5. Comments and annotations

### What he means

In Claude (artifacts, Claude Code's plan review) and Cursor (its browser and design mode), a
comment is an instruction to an agent, attached to an exact spot, and the agent answers in
the thread with a change you can accept. The loop is: point, say what's wrong, the agent
fixes it, you see before and after, you accept. Comments there also carry context the agent
needs (the element, its code, a crop of the screen) without the user explaining it.

Ours: one flat note per layer (`design_comment`: `node_id`, `body`, `author`, `resolved_at`),
a list in the right panel (`apps/sheet/src/panels.rs`), pins at the layer's top right
(`editor_view.rs` ~1168), and two MCP tools (`listComments`, `resolveComment`). No replies,
no position, no markup, no link to the change that fixed it, no way to hand one to an agent.

### What we build

**Anchors.** A comment points at something exact, and survives edits.

```rust
pub enum Anchor {
    Node { node: NodeId, at: Option<[f32; 2]> },      // point inside the node, 0..1
    Region { page: PageId, rect: Rect, nodes: Vec<NodeId> }, // drag a box; nodes under it at creation
    Text { node: NodeId, range: Range<usize> },        // a word in a heading
    Canvas { page: PageId, at: [f32; 2] },            // empty space ("add a footer here")
}
```

If the anchored node is deleted, the comment stays, marked "layer removed", with its last
known position. It doesn't vanish.

**Threads with status.**

```rust
pub enum Status {
    Open,
    Assigned { agent: AgentTarget },          // waiting for an agent to pick it up
    Working { agent: AgentId, since: Ms },    // shown live with the agent's avatar
    Proposed { branch: BranchId },            // agent's fix waits on a draft branch
    Resolved { by: Actor, txns: Vec<TxnId> },
    Dismissed { by: Actor },
}
```

Each thread has messages from the user or agents. Replies, edits, reactions are kept small:
no rich text beyond inline code and mentions.

**Markup.** Draw on the canvas while commenting: arrow, box, freehand, highlight. Stored
with the thread as vector shapes in canvas coordinates, never in the `Document`. They show
when the thread is open or hovered. An agent reading the thread gets them as a description
plus the annotated crop.

**Context for agents, gathered automatically.** `getCommentContext(threadId)` returns:

- the thread and markup,
- a PNG crop of the anchor area with markup drawn on it (from `capture.rs`),
- the anchored nodes' HTML and computed styles (we have `getWebHTML` and
  `getComputedStyles` already),
- the component and variant the node belongs to, if any.

So "make this less cramped" on a card is enough. The user doesn't paste anything.

**Fix proposals as drafts.** When an agent works a comment, its edits go to a branch
(branches already exist and already have conflict review). The thread shows "Proposed fix",
a before/after slider on the anchor crop, and Apply / Discard / Reply. Apply merges the
branch and resolves the thread with the transaction ids. History links the version to the
thread.

For tiny fixes a user can choose "apply directly" per thread, skipping the branch.

**Getting comments to agents.** MCP is pull-based. Three ways, in order of effort:

1. Agents call `listComments({ status: "assigned" })` at the start of work. The design
   skill already tells agents to check comments; strengthen that.
2. A blocking `waitForComments` tool (long poll, returns when a thread is assigned to
   this agent kind). A user can leave an agent in a loop on it.
3. "Fix with…" in the thread menu launches the configured agent CLI headless (Claude Code
   `claude -p`, Codex, opencode), with a prompt naming the thread id. `sheet-setup` already
   knows which clients are installed. This is opt-in per agent in Settings → Agents, shows
   the exact command before the first run, and never runs without the user pressing it.

**Mentions.** `@claude`, `@codex`, `@cursor` in a message assign the thread to that agent kind
(`AgentKind` in `presence.rs`). `@any` lets whoever is connected take it.

**Batch review.** Press `C`, drop five pins with notes, then "Send 5 to agent". The agent gets
them as one job, makes one branch, and each thread gets its own before/after. This is the
review flow designers actually do.

**Agents comment too.** `createComment` for agents: "I couldn't find a brand color for
errors, used #E5484D, change it?" Agent questions show as threads waiting on the user, with a
dot on the Comments tab.

### UX

- `C` enters comment mode. Click for a point, drag for a region, click text for a range.
  Composer appears at the pin, `⌘↩` sends, `⇧⌘↩` sends and assigns to the default agent.
- Pins are numbered, coloured by status (open, working with the agent avatar pulsing,
  proposed, resolved hidden by default).
- The Comments tab lists threads by status, filterable by page, agent, author.
- Opening a thread focuses the camera on its anchor and dims everything else slightly.
- Resolved threads collapse into the version history entry that resolved them.

### Data and API changes

- Schema migration in `sheet-db/src/lib.rs`: new `comment_thread` (anchor JSON, status JSON,
  page id, created/updated) and `comment_message` (thread id, author kind, author id, body,
  created/edited) and `comment_markup` (thread id, shapes JSON). Move existing
  `design_comment` rows into one-message threads with `Anchor::Node`. Keep reading the old
  table until the migration has shipped in one release, then drop it.
- Anchor and Status serialize as tagged JSON (`{"kind": "node", ...}`), parsed at the db
  boundary into the enums above. Bad rows produce an error that names the thread and leaves
  other threads readable.
- MCP tools: `listComments` (filters), `getCommentContext`, `createComment`,
  `replyToComment`, `claimComment` (sets Working, fails if another agent holds it, same claim
  window as node claims), `proposeFix` (links a branch), `resolveComment` (takes txn ids),
  `waitForComments`. Update `tools.json` and the skill.
- Comment edits are not document transactions. They are db writes with their own log, so
  undo in the canvas doesn't undo a reply.

### Done when

- [ ] Point, region, text and canvas anchors survive moves, resizes and reparenting.
- [ ] A comment assigned to Claude Code gets picked up through `waitForComments`, fixed on a
      branch, shown before/after, applied with one click.
- [x] Batch of five turns into one branch with five per-thread diffs.
- [x] Old databases open with old comments intact as threads.
- [ ] Tests for anchor resolution, status transitions (illegal ones rejected), migration, and
      every new MCP tool.

---

## 6. 3D on the canvas

### What we want

Drop a 3D model or a Gaussian splat into a design: a product spinning on a landing page, a
3D icon, a scanned room behind a hero headline. Set the camera, lighting, auto-rotate, and
animate the camera with the Motion panel.

### Model

Same pattern as shaders: a real element with data attributes, rendered as a live surface.

```html
<div data-3d="model" data-3d-src="asset:abc123"
     data-3d-params='{"camera":{"orbit":[30,15],"distance":2.4,"fov":35},
                      "light":"studio","autorotate":0.2,"background":"transparent"}'></div>

<div data-3d="splat" data-3d-src="asset:def456"
     data-3d-params='{"camera":{...},"shDegree":2,"pointBudget":2000000}'></div>
```

- The box is a normal CSS box. Layout, radius, clipping, shadows, glass on top all keep
  working.
- Params are typed when parsed (2.1). Ops: the usual attribute ops, so undo works.
- Camera keyframes use CSS custom properties (`--3d-orbit-x`, `--3d-distance`) so
  `@keyframes` and transitions can animate them, and Play can drive them by drag (orbit on
  drag is an interaction from 2.3).

### Crate: `sheet-3d`

- **Models:** glTF 2.0 / GLB through the `gltf` crate. A small PBR renderer in wgpu
  (metal-roughness, one environment map, 3 to 4 lighting presets, shadows as a soft ground
  contact shadow). Animations embedded in the glTF play in Play. Draco and meshopt
  compression later.
- **Splats:** `.ply`, `.splat`, `.spz`. GPU radix sort in a wgpu compute pass each frame the
  camera moves, spherical harmonics up to degree 3, a point budget that drops detail while
  panning the canvas and restores it when still. Study the open-source Rust splat renderers
  (Brush, web-splat) before writing ours. Check licences before borrowing anything.
- Depends on `sheet-render`'s live surface trait. `sheet-model` stays free of GPU code.

### Performance budget

- Offscreen 3D nodes don't render. Thumbnails take one still frame.
- At canvas zoom below 25%, render at reduced resolution.
- A frame with one 2M-splat scene holds 60 fps on an M1 when the camera isn't moving, and
  stays responsive when it is.

### Export

| Target | Output |
| --- | --- |
| PNG / JPG | Exact, through capture. |
| HTML | `<model-viewer>` for glTF (one script tag, attributes map closely). For splats, a pinned three.js plus a splat renderer, loaded from a CDN with an option to inline. Camera params carry over. |
| React | Same, as components. |
| Assets | Exported next to the HTML, not inlined, with a size note. |

### MCP

`insertModel`, `insertSplat`, `style3d` (camera, light, autorotate). Agents can position a
camera by description ("three-quarter view from above") because the params are plain numbers.
No generated 3D from a hosted model; users bring files.

### Done when

- [ ] Khronos glTF sample models (DamagedHelmet, etc.) render correctly against reference.
- [ ] A public splat scene renders without sort artifacts while orbiting.
- [ ] HTML export shows the same framing in a browser.

---

## 7. Figma import

This is the gap that decides whether people can switch at all. Nobody leaves a tool if their
work stays behind. Paper's import being "surprisingly bad" is the opening.

### Three ways in

| Path | What it gets | Effort |
| --- | --- | --- |
| **Paste** from Figma | Selected layers, fast, no setup | Medium |
| **`.fig` file** (File → Save local copy) | Whole file, images included, offline | Medium, shares the paste decoder |
| **REST API** with a personal access token | Whole file, images, variables (Enterprise only for variables API), comments | Medium |

Paste first, because that's what people try first.

**Decoding Figma's own format.** When you copy in Figma, the clipboard HTML carries
`(figmeta)` and `(figma)` base64 blocks. The second is a `fig-kiwi` archive: a header,
then compressed chunks holding a Kiwi schema and the node data in that schema. `.fig` files
are a zip with the same archive (`canvas.fig`) plus images and a thumbnail. One decoder,
`sheet-figma` crate:

1. Read the `fig-kiwi` header and chunks (deflate and zstd both appear in the wild).
2. Decode the schema, then the message with it. Don't hardcode Figma's schema; it ships in
   every file, so read it from the file. This survives Figma changing fields.
3. Turn the node changes into a tree.
4. Map to Sheet nodes and CSS (below), emit one `Transaction`.

Pasted content refers to images by hash without the bytes. On paste, show the layers with
image placeholders and offer "Fetch images" (REST token) or "Drop the .fig to fill them".
Say this clearly in the import report.

The format is undocumented and can change. Keep a corpus of real clipboard payloads and
`.fig` files as test fixtures (our own test files, not other people's), and treat a decode
failure as a clear error: "Sheet couldn't read this Figma data (format version N). Nothing
was imported. Try File → Save local copy and import the .fig, or report the version."

### Mapping, where import quality is won or lost

| Figma | Sheet |
| --- | --- |
| Frame with auto layout | `display:flex`, direction, `gap`, padding, align, `flex-wrap`, space-between |
| Hug / fill / fixed sizing | `width:auto` / `flex:1` or `100%` / fixed px, per axis |
| Absolute-positioned child in auto layout | `position:absolute` |
| Constraints in non-auto-layout frames | absolute position plus our constraints model (`constraints.rs`) |
| Min/max width/height | `min-width` etc. |
| Corner radius, per corner, smoothing | `border-radius`; smoothing noted (CSS can't) |
| Fills: solid, linear, radial, angular, image | background layers; angular becomes `conic-gradient`; image fills with scale mode to `background-size` |
| Strokes, inside/center/outside, per side | `border` (inside), `outline` or box-shadow spread for outside, per-side widths |
| Drop / inner shadow, layer blur, background blur | `box-shadow`, `filter: blur`, `backdrop-filter` |
| Blend modes | `mix-blend-mode` |
| Text, mixed styles in one layer | inline spans in our inline formatting context, with fonts, weight, size, line height, letter spacing, case, decoration, lists |
| Text auto-resize modes | width/height auto behaviour |
| Vectors and boolean ops | inline SVG (vector networks flattened to paths) |
| Components, variants, properties | Sheet components with props (`components.rs`): variant props, boolean props, text props, instance swap as slot |
| Instances with overrides | instances with prop values, then per-node overrides |
| Variables and modes | CSS custom properties with `[data-theme]` modes (`variables.rs`, `variable_modes.rs`) |
| Text and color styles | variables or classes, named after the style |
| Pages | pages |
| Sections | frames with a label |
| Masks | `clip-path` or `overflow:hidden` parents |
| Grids (layout grids) | guides only |

Name layers and classes from Figma names, slugged, so exports read well.

### Measuring it

"Better than Paper" has to be a number.

- A fidelity suite in `sheet-figma/tests`: for each fixture, render Figma's own PNG (taken
  once via REST and checked in) and our capture of the import, compute a perceptual diff
  score per frame.
- CI fails when a fixture's score drops.
- Track "editable structure" too: share of frames that came in as flex rather than
  absolute boxes. A pixel-perfect import of absolutely positioned boxes is useless for
  editing; Paper's weakness is likely there.
- An import report after every import: what came in, what was approximated (smoothing,
  unsupported effects), what was dropped, with the layer names.

### Optional: a Sheet plugin for Figma

An open-source Figma plugin can read the full node tree through the Plugin API, including
image bytes, variables and component properties, without decoding anything. It would export
a Sheet JSON payload to a file or clipboard. Whether a published plugin can POST to
`127.0.0.1:4100` directly needs checking against Figma's plugin network rules before we
promise it.

### Also: import from Paper

People cancelling Paper need their Paper work. Paper exports HTML/JSX and its MCP has
`get_jsx`. We already import HTML, JSX and TSX (`html.rs`, `jsx.rs`). Add an "Import from
Paper" entry that explains the steps, and a fixture set of Paper exports to keep import
correct. Small effort, big switching value.

### Done when

- [ ] Paste of a typical product screen (auto layout, components, text styles, icons) gives
      editable flex layout and a diff score within target.
- [x] `.fig` import of a 50-frame file finishes in under 10 s with images.
- [x] Variables with light/dark modes come in as working Sheet modes.
- [ ] Every decode failure leaves the document unchanged and says what to try next.

---

## 8. Order of work

Sized S / M / L / XL, not dated. Tracks can run in parallel where the dependency column says
so.

| # | Milestone | Size | Depends on |
| --- | --- | --- | --- |
| M0 | Live surfaces refactor, shaders moved onto it | M | none |
| M0 | Big asset storage | S | none |
| M0 | Interaction model in `sheet-model` + ops + HTML/React export runtime | M | none |
| M1 | **Play Tier 1** (native, states, transitions, keyframes, inputs, scroll) | L | interactions |
| M1 | **Play Tier 2** (browser, live reload, React mode) | M | interactions |
| M1 | **Comments v2 core**: threads, anchors, statuses, migration, new MCP tools, `getCommentContext` | L | none |
| M2 | Comments: markup, fix proposals on branches, before/after, batch, `waitForComments` | L | M1 comments |
| M2 | **Liquid Glass** canvas rendering, presets, inspector, MCP, PNG export | M | live surfaces |
| M2 | **Figma paste** decoder + mapping + import report + fidelity suite | XL | big assets for images |
| M3 | Glass HTML/React/SwiftUI export, press states in Play, glass groups | M | glass, Play |
| M3 | Figma `.fig` and REST import | M | Figma paste |
| M3 | "Fix with…" agent launch, mentions | M | comments M2 |
| M3 | Import from Paper | S | none |
| M4 | **3D models** (glTF) with export | L | live surfaces, big assets |
| M5 | **Gaussian splats** with export | XL | 3D |
| M5 | Play Tier 3 window (only if Tier 2 feels clunky) | M | Play Tier 2 |

Why this order:

- Play is the stated top priority and its foundation (interactions) also feeds glass press
  states and 3D orbit.
- Comments v2 is the cheapest public answer to the tweet and it sits on our strongest
  advantage: agents already work in Sheet. Starting it in M1 alongside Play means the loudest
  complaint is answered early.
- Glass is mostly done in `rune-fx`; the work is plumbing. High demo value per hour.
- Figma import is the largest risk (undocumented format) and the largest switching value, so
  it starts in M2 with a fidelity suite from day one.
- 3D and splats are impressive but nobody switches tools over them. They come last.

---

## 9. Things to ship alongside, so switching is easy

- **Launch page per feature** on `apps/site`, each with a short screen recording: Play with
  an agent editing live, glass over a photo, a comment fixed by Claude with before/after,
  a Figma file pasted in.
- **"Coming from Paper" guide** in the docs: MCP setup (one click through `sheet-setup`),
  importing Paper work, the tool name mapping (`write_html` ↔ `writeHtml`, etc.).
- **Skill updates** in `skills/sheet-design-guide` for every new tool, copied to
  `~/.agents/skills` and `~/.claude/skills` as `AGENTS.md` says.
- **Benchmarks we publish**: Figma import fidelity scores, Play latency, MCP write latency.
  Numbers anyone can rerun, because the code is open.

---

## 10. Risks

| Risk | Mitigation |
| --- | --- |
| Figma changes its binary format | Read the schema from each file, keep fixtures, offer `.fig` and REST as fallbacks, clear errors |
| Native Play drifts from browsers | Tier 2 always available; every drift becomes a CSS/layout test |
| Glass looks wrong on the web export | Exact in PNG; honest fallbacks per browser; document what each browser shows |
| Splat performance on integrated GPUs | Point budget, reduced resolution while panning, pause offscreen |
| Comments-to-agent loop needs agents to poll | Three delivery options; the launch option needs no agent cooperation |
| Big assets bloat the data folder | Content-addressed dedup, size caps, archive view shows sizes |
| Scope creep across five tracks | Each milestone has a "done when" list; nothing in M4/M5 starts before M1 ships |

---

## 11. Open questions

1. Play Tier 3: do we want an in-app webview window at all, or is the browser enough? This
   needs a call after using Tier 2 for a while.
2. React in Play: vendor a React UMD build into the app (about 140 KB), or load it from a
   CDN and require a network for React mode?
3. "Fix with…" launches local agent CLIs. Comfortable shipping that, opt-in, or keep it to
   MCP pulls only?
4. Figma REST import needs a personal access token stored locally. Plain in the SQLite file,
   or in the OS keychain?
5. Splats: which formats matter most to you first, `.ply` from training tools or `.spz` for
   size?
6. Should the SwiftUI glass export grow into a general SwiftUI export later? It would be a
   real differentiator for iOS designers, and it's a big job.

## 12. Implementation status

The workflows and checks are documented in [the native app guide](apps/native/README.md).

| Track | In this checkout | Still to verify or extend |
| --- | --- | --- |
| Play | Native Play supports a device viewport. Compare opens a matching native capture alongside the browser frame. Signed HTML and React previews follow saved revisions, preserve navigation history, and show offline 3D stills that refresh on orbit release. Chromium exercised viewport queries, navigation, live revisions, materials and frame scoping. Active native Play measured 4.14 ms CPU p95 at a 120 Hz virtual cadence on M4, with 74.1 fps wall throughput in the GPU-waiting headless run. [Latency](apps/native/LATENCY.md) | Representative cross-browser visual diffs and the M1 120 fps acceptance target. The optional LAN listener and separate embedded window are deferred. |
| Review | Migrated threads, anchor markup, scoped context, batch assignment, author and agent filters, activity history, and draft apply. Tests exercise five separate before-and-after crops from one draft, batch MCP claiming, and exact argv for a local fake agent executable. | Live CLI review with a configured external account. Exact native text ranges cover one shaped UTF-8 run. Text transforms or selection across separate authored runs can fall back to a layer anchor. |
| Liquid Glass | Canvas presets, press feedback, native captures, SwiftUI export, and pairwise merging for nearby lenses with matching optics. Chromium exercised interactive refraction in HTML and React, macOS WebKit rendered the fallback, and SwiftUI output type-checked for iOS 26. At 1× and 3× the canvas and PNG differed by at most 2/255 per channel. The M4 20-lens workload completed 67.1 fps at 2× with two GPU submissions in flight. [Glass verification](apps/native/README.md#native-liquid-glass-verification) | Comparison with real iOS glass on a device, exact grain parity across crop origins, display presentation, and joining three or more lenses in one surface. |
| Figma and Paper | Two authentic clipboard fixtures, atomic file and image import into Main or a draft, and a recorded REST round trip. The Figma Auto Layout Playground imported 8,681 layers and 221 decoded images in 3.25 seconds. Two sampled auto layouts matched Figma's reference geometry. On the simple PNG reference, 0.5% of pixels exceeded the stated tolerance. Paper React CSS and SVG import round-tripped as editable layers in a fixture. [Figma results](apps/native/crates/sheet-figma/ACCEPTANCE.md) | A live credentialed Figma URL import, broader image comparisons, and an export captured from a running Paper desktop session. |
| 3D | Native Play supports rigid transforms, skinning, morph weights and CSS camera motion. Gaussian PLY and SPZ include directional color through degree three, and depth order uses a stable GPU radix sort. Dragging reduces the active splat budget, and ending the drag restores authored detail. Verified Khronos texture, skin and morph samples and a public Gaussian scene. On M4, the 2M-point offscreen test drew a fixed camera at 30.45 ms median and a moving camera with the drag budget at 10.53 ms median. [Native 3D verification](apps/native/README.md#native-3d-verification) | M1 frame-rate measurement, full-detail redrawing at 60 fps, matching interactive browser framing across real assets, and the advanced glTF material features. |
| Switching | Feature guides with native app recordings, Paper MCP tool mappings, import instructions, skill references and reproducible benchmarks. | A live side-by-side switching trial with Paper. |
