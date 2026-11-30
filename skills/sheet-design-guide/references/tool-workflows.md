# Sheet MCP tool workflows

Select tools, preserve the target, and finish safely. Grounded in
`native/crates/sheet-server/src/tools.rs` and `native/crates/sheet-server/src/tools.json`.

## Contents

- [Target model](#target-model)
- [Tool map](#tool-map)
- [Create a new design](#create-a-new-design)
- [Edit an existing design](#edit-an-existing-design)
- [Use branches safely](#use-branches-safely)
- [Work from element comments](#work-from-element-comments)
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
| `listComments` | Comments pinned to elements: open by default, filter by `nodeId`, `status` (`open`, `resolved`, `all`); each carries the element's current tag, id, class, and text |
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
| `resolveComment` | Mark a comment resolved after acting on it (`resolved: false` reopens). Does not touch the document or its revision |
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
4. `createFrame` with a preset from `listFramePresets` (for example
   `"iPhone 16"`) or a width and height. Page 1 starts empty and has no edge,
   and the frame lands on it white, free-positioned and named, exactly as the
   editor's Frame tool makes one. Keep the returned `nodeId`. Each additional
   screen or variant is another `createFrame`, which sets itself about 48px to
   the right of the last; never a child of the first and never a bigger frame.
   Then one `applyWebTransaction` with base typography and reusable classes
   (built on the variables) and the frame's first content, inserted with
   `parentId: nodeId`. Use `createPage` only when the
   user asks for separate pages.
5. Add sections with one transaction each: nodes first, then the rules that
   style them.
6. Define components (`component.define`) for genuinely repeated structures, then
   place them with `instance.create`.
7. Add icons with `insertIcon` (library) or `insertSvg` (your own SVG markup,
   such as a logo; shapes, groups and gradients only, with `currentColor` so
   `styleIcon` can recolour it), and any shader backdrops with `insertShader`.
8. `getWebScreenshot`; inspect it with the vision or non-vision path below.
9. Patch the largest verified issues, then render again.
10. Return the design's editor URL from `listDesigns`.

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

## Work from element comments

Comments are notes people pin to one element of a design. They are stored beside
the document, so they never show up in `getWebDocument`, HTML, CSS, or exports,
and answering one is an ordinary edit.

1. `listComments { designId }` for open comments, or add `nodeId` to read one
   element. Use `status: "all"` to see what was already resolved. Add the same
   `draftId` you use for edits when working on a branch.
2. For each comment, read the named node with `getWebDocument` (or rely on the
   `element` summary for a quick look) and decide whether the request is clear.
3. Make the smallest change that answers it: `node.patch` for one element,
   `rule.patch` only when the comment is about a shared class and the blast
   radius is acceptable. Send the revision you last read.
4. Check the result with `getWebScreenshot` or the structural path below.
5. `resolveComment { designId, commentId }` for each comment you answered. Leave
   unclear, declined, or `element.exists: false` comments open and say why.

A comment on a node inside a component template is about the template; change
the template, not one instance, unless the comment is about a single instance.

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

Inspect the PNG using the rubric in `design-craft.md`. Fix the largest visible
issue and render again.

### Without image vision

Do not pretend to inspect pixels.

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
