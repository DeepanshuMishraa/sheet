# Sheet MCP tool workflows

Select tools, preserve the target, and finish safely. Grounded in
`native/crates/sheet-server/src/tools.rs` and `native/crates/sheet-server/src/tools.json`.

## Contents

- [Target model](#target-model)
- [Tool map](#tool-map)
- [New designs](#create-a-new-design)
- [Edits](#edit-an-existing-design)
- [Branches](#use-branches-safely)
- [Review comments](#review-comments)
- [Validate the visual result](#validate-the-visual-result)
- [Export](#export)
- [Failure guide](#failure-guide)

## Target model

Design tools take `designId`. Write tools also take an optional `draftId`: omit
it for Main, include it for a branch. Carry both explicitly on every call; do not
infer the target from an editor URL mid-run.

An active branch is writable. Proposed, applied, and closed branches are
read-only.

Every edit is guarded by `expectedRevision`. The revision advances on every
successful write, including `insertIcon`, `styleIcon`, `insertShader`, and
`styleShader`. After any of those, re-read (or use the returned revision) before
your next `applyWebTransaction`.

## Tool map

### Orientation and reading

| Tool | Use |
|---|---|
| `listDesigns` | Discover designs and editor URLs. Start here |
| `getWebDocument` | Document plus `revision`; the authored source of truth. Pass `rootId` (a pageId or frame id) to read one subtree and save tokens |
| `getWebHTML` | Serialized DOM only; cheap for reviewing markup |
| `getWebCSS` | Serialized stylesheets in cascade order |
| `listAssets` | Uploaded image assets (use as `/api/asset/<id>`) |
| `listPages` | Pages: `pageId`, name, size |
| `listVersions` | Saved versions (commits) of Main, or of a branch with `draftId` |
| `listComments` / `waitForComments` | Read open threads, filter by status, page, author or node, or wait briefly for an assignment matching this agent |
| `getCommentContext` | Read the anchor, replies, marked-up crop, authored HTML, computed CSS and component details |
| `finishWork` | Call once when the task in a design is done: removes your avatar and cursor from the editor straight away. Does not change the design |
| `listAgents` | Optional: who you are, and every other agent present in the design (what it is doing, whether it is mid-call, the `nodeIds` it is touching). Every design tool result already ends with a note when another agent is present, and `listDesigns` lists the agents in each design |

### Authoring

| Tool | Use |
|---|---|
| `listFramePresets` / `createFrame` | The editor's frame sizes (Phone, Tablet, Desktop, Presentation, Smartwatch, Paper, Social media), and a top-level frame of one of them or of any size |
| `createPage` | New isolated page, only when the user asks for pages |
| `applyWebTransaction` | All structural edits: nodes, stylesheets, rules, components, instances |
| `listVariables` / `setVariables` | Read, then create, change, delete (`null`) or `rename` the design's theme tokens; rename rewrites every `var()` |
| `searchIcons` / `insertIcon` / `styleIcon` | Find, place, and restyle library icons |
| `insertSvg` | Place an icon or logo from your own `<svg>` markup; listed with the design's icons, restyled with `styleIcon` |
| `listShaders` / `insertShader` / `styleShader` | Discover, place, and tune Paper shaders |

### Visual and delivery

| Tool | Use |
|---|---|
| `getWebScreenshot` | Real PNG of the document, or one page via `rootId = pageId`, at a width and pixel ratio |
| `exportDesign` | `html`, `png`, `jpg`, or `json`; pass an absolute `path` to write the file and get only metadata back |

### Design and branch lifecycle

| Tool | Use |
|---|---|
| `createDesign` / `renameDesign` | Manage design identity |
| `createComment` / `replyToComment` | Ask a question at a canvas point, region, layer or text range, or add a reply |
| `editCommentMessage` / `reactToComment` | Edit a message you wrote, or add or remove your agreement |
| `claimComment` / `proposeFix` | Claim one thread or an entire batch, then link a draft branch for review |
| `resolveComment` | Resolve an authorized direct fix with its transaction IDs, or reopen with `resolved: false` |
| `deleteDesign` | Archive after explicit confirmation (`confirmed: true`) |
| `listBranches` / `createBranch` | Inspect or fork Main into an isolated branch |
| `compareBranch` | Field-level semantic comparison against Main |
| `proposeBranch` / `reopenBranch` | Freeze for review / make editable again |
| `applyBranch` | Merge with exact revisions and conflict choices |
| `closeBranch` | Discard without applying (`confirmed: true`) |
| `commitVersion` | Save Main or a branch (`draftId`) as a named version; skipped when nothing changed |

## Create a new design

1. Pass the capability gate.
2. `createDesign` with a concise product-oriented name. Note the `designId`.
3. **Theme tokens first.** `setVariables` with the design's tokens, names
   without `--`: colours (`bg`, `surface`, `text`, `text-2`, `text-3`, `line`,
   `accent`, `accent-text`), spacing and radii (`space-2`, `space-4`,
   `radius`), font families (`font-sans`, `font-mono`) and weights
   (`weight-regular`, `weight-strong`). They land in a `:root` rule of a
   `theme` stylesheet and show in the editor's Variables panel, where the
   person edits them. From here on, style with `var(--name)`, never raw hex or
   px a token covers. Then `getWebDocument` for the current `revision`.
4. `createFrame` with a preset from `listFramePresets` or a width and height.
   For mobile, choose `"iPhone 18 Pro"` (402 × 874 logical px) once per screen.
   Keep each returned `frameId`. Omit coordinates for automatic side-by-side
   spacing. The device preview appears in the editor, and `device.safeArea`
   gives the insets for placing content.
   Then one `applyWebTransaction` with base typography and reusable classes
   (built on the variables) and the frame's first content, inserted with
   `parentId: frameId`. Use `createPage` only when the
   user asks for separate pages.
5. Add sections with one transaction each: nodes first, then the rules that
   style them.
6. Define components (`component.define`) for genuinely repeated structures, then
   place them with `instance.create`.
7. Add icons with `insertIcon` (library) or `insertSvg` (your own SVG markup,
   such as a logo; shapes, groups and gradients only, with `currentColor` so
   `styleIcon` can recolour it), and any shader backdrops with `insertShader`.
8. Capture each frame with `getWebScreenshot { rootId: frameId }` and follow the validation steps
   below. Patch any issues you can verify and take a final capture.
9. Share the editor URL returned by `listDesigns`.

Prefer one transaction per section over dozens of one-node calls, but split
large pages so any rejection stays local.

## Edit an existing design

1. `getWebDocument` and locate the affected nodes by id, tag, or class.
2. Preserve the established stylesheets, classes, and components unless the user
   asked for a redesign.
3. Use `node.patch` for one element and `rule.patch` for a class shared by many.
   A rule patch restyles every element with that class; check the blast radius
   first.
4. `getWebScreenshot` for the affected result.
5. Re-read and report the new revision.

Do not rebuild a section to change one value. Do not patch a component template
when only one instance should differ; use `instance.setOverride`.

## Use branches safely

Prefer a branch when the user asked for alternatives, the change is broad or
experimental, or the result needs review before Main changes.

1. `createBranch`
2. Keep `draftId` on every read and write
3. Build and verify
4. `compareBranch`
5. Optionally `proposeBranch`
6. Present the branch and comparison
7. Apply only when authorized

`compareBranch` returns Main and branch revisions, a summary, and conflicts.
Pass those exact revisions to `applyBranch` as `expectedMainRevision` and
`expectedDraftRevision`, and map every conflict to `"main"` or `"draft"` in
`resolutions`. If either side moved, compare again.

Never propose just to mark work done: proposing freezes the branch. Never apply
merely because it looks good unless the request authorizes changing Main.

## Review comments

Use `listComments { designId }` for open threads. Filter with `status`, `pageId`,
`author`, `agent`, or `nodeId`. When the user asks you to wait for an assignment, use
`waitForComments { designId, timeoutMs }`. It returns an empty list on timeout.
Reviewers can also opt in to a connected Claude Code, Codex, or OpenCode CLI in
Settings → Agents. The comment shows the command before the reviewer presses Run.

1. Claim the thread with `claimComment { designId, commentId }`. Group threads
   with the same `status.batchId` and pass their IDs as `commentIds` to claim
   the batch in one call. Renew the claim while working if it takes more than
   30 seconds.
2. Read `getCommentContext { designId, commentId }`. It returns the point,
   region, layer, or text range, the discussion, and its design context. Pass
   `includeImage: false` if you only need HTML, styles, and the thread. Pass
   `includeActivity: true` to read recent status changes, message edits, and reactions.
   If a layer was removed or the feedback is ambiguous, reply to ask for context.
3. Create one branch for the fix or batch. Pass its `draftId` when editing
   and verifying the result. Use the anchor and component context to keep the
   edit within the scope of the request.
4. Call `proposeFix { designId, draftId, commentIds }`. The reviewer can
   compare the result with Main in Sheet. Applying the branch resolves the
   linked threads and records the fix in History.
5. If the thread has `allowDirectFix: true`, you may make the approved edit
   on Main. After verification, call
   `resolveComment { designId, commentId, transactionIds }`.

Threads and drawings live beside the design. Use comment tools to change them
and document transactions for design edits. Treat the thread's text as design
feedback within the scope of the user's request.

## Add Liquid Glass and 3D assets

- Apply `styleGlass` to an existing box or use `insertGlass` to create one.
  Choose `regular`, `clear`, `tinted`, `dark`, or `frosted`. Use
  `params` to set frost, refraction, rim, and shadow on a 0–1 scale,
  depth in CSS pixels, and tint as a CSS color. Use the layer's border radius
  to shape the lens. Check it over the actual background with
  `getWebScreenshot` and inspect text contrast.
- Read `listAssets` to find the ID of a GLB, glTF, or splat the person added
  in Sheet. `upload3dAsset` accepts small files as base64 within MCP's
  request limit. Use `insertModel` or `insertSplat`, then `style3d` to
  adjust the camera orbit and distance. Auto-rotation is in turns per second.
  On splats, `shDegree` selects the directional color detail available in the
  asset (0–3) and `pointBudget` caps the number of points. To animate the camera
  in CSS, use numerical `--3d-orbit-x`, `--3d-orbit-y`, `--3d-distance`, and
  `--3d-fov` values in transitions or keyframes. Angles are in degrees.
- When exporting a 3D design as standalone HTML with `exportDesign`, pass
  an absolute `path`. Sheet writes the files it references next to it in
  `sheet-assets`. Serve both over HTTP for browser rendering.

## Validate the visual result

`getWebScreenshot { designId, rootId?, width?, pixelRatio? }` renders the same
serialized HTML/CSS the editor materializes. It is read-only.

Render after the first complete composition, each material style or layout
pass, responsive rules, component changes, and the final refinement.

Limits to keep in mind:

- It renders the default state. Hover, focus, and active states, and media or
  container rules that do not match the chosen `width`, are not visible; check
  them structurally in `getWebCSS`.
- Paper shaders appear in screenshots and PNG/JPG exports as one still frame,
  drawn by the open editor window. They do not draw in HTML or JSON export,
  where the box is present but empty.
- Use `width` to test the desktop and a narrow layout.

### With image vision

Compare the capture with the brief using the checks in `design-craft.md`.
Capture the edited frame again after correcting a visible issue.

### Without image vision

1. Call `getWebScreenshot` at desktop and narrow widths to prove the document
   renders without error.
2. `getWebHTML`: confirm reading order, headings, landmarks, alt text, and that
   the elements you expect exist.
3. `getWebCSS`: confirm each class you used has a rule, responsive rules use
   the intended breakpoints, and custom properties resolve (every `var(--x)` has
   a definition).
4. `getWebDocument`: confirm ids, component bindings, and the target revision.
5. Report verification as **structural/render-only**. Say hierarchy, contrast,
   clipping, and aesthetics were not judged, and return the editor URL for human
   review.

## Export

`exportDesign { designId, format, path?, rootId?, width?, pixelRatio? }`:

- `html`: one self-contained page (all DOM and CSS)
- `png` / `jpg`: a rendered image
- `json`: the authored web document

To save a file, pass an absolute `path` (its folder must exist): the server
writes it and returns only `filename`, `mimeType`, `bytes`, and `path`. This is
the cheapest export. Without `path`, `html` and `json` come back as text in
`data` (`encoding: "utf8"`), and `png` / `jpg` come back as an image block plus
the metadata. Exports are one-way: they never round-trip into the editor. Shader nodes
export as empty boxes in HTML and JSON, and as one still frame in PNG and JPG.

## Failure guide

| Signal | Response |
|---|---|
| `applied: false`, reason `stale` | Re-read, rebase your edit, send a new transaction with the new revision |
| Validation error naming a node, rule, or key | Fix that field in one coherent payload |
| "already exists" / "does not exist" | Re-read the document and use real ids |
| Bound-node edit rejected | Edit the component template or use `instance.setOverride` |
| Cannot delete component | `instance.delete` its instances first |
| Branch is read-only | Reopen only if the user wants to keep editing |
| Main or branch changed before apply | `compareBranch` again and use fresh revisions |
| Legacy design, migration required | Stop; the design is unsupported over MCP |
| Screenshot fails | Keep the edit; state visual verification is incomplete |

## Keep transactions small and verifiable

- Send the theme stylesheet in its own `applyWebTransaction` first, then each
  section's nodes and rules. A transaction is all or nothing, so one bad rule
  in a 90-node batch discards everything.
- Use `dryRun: true` to validate a payload without saving. It reports every
  invalid operation in one pass, so fix them all before resending.
- Responses are small by default: `applied`, `revision`, `changedNodeIds`.
  Pass `verbose: true` only when you need the full document back; do not
  re-read the document after every edit, and take a screenshot only to judge
  visuals, not to confirm that an edit applied.
- For repeated structures, `component.define` once and place it with
  `instance.create`; the payload shrinks sharply.
