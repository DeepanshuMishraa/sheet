# Web document and transaction schema

Exact shapes for `getWebDocument` and `applyWebTransaction`. Grounded in
`apps/native/crates/sheet-model/src/` (`lib.rs`, `ops.rs`, `components.rs`).

## Contents

- [Envelope](#envelope)
- [Document shape](#document-shape)
- [Nodes](#nodes)
- [Stylesheets and rules](#stylesheets-and-rules)
- [Components and instances](#components-and-instances)
- [Operations](#operations)
- [Validation limits](#validation-limits)
- [Pages and layer names](#pages-and-layer-names)
- [Icons and shaders](#icons-and-shaders)

## Envelope

```json
{
  "designId": "design_...",
  "draftId": "optional branch id",
  "expectedRevision": 3,
  "transaction": {
    "id": "landing-hero-1",
    "label": "Add hero section",
    "operations": []
  }
}
```

- `expectedRevision` is the `revision` from your last `getWebDocument` (or the
  previous transaction's result). A stale value returns `applied: false` with
  reason `stale`; nothing is written.
- `transaction.id` is an idempotency key: reuse it only to retry the identical
  transaction. `label` appears in history.
- Operations run in order; the whole transaction applies or none of it does.
  1–2000 operations.
- Omit `draftId` for Main. A branch write needs an active branch.

A committed write returns `{ applied: true, revision, changedNodeIds }`.
Pass top-level `verbose: true` to include the full document on a new write.
An identical retry already recorded returns `duplicate: true` and an empty
`changedNodeIds`. A stale write returns `{ applied: false, reason: "stale",
revision }`. Re-read and replan before sending a new transaction.

Use top-level `dryRun: true` to validate against the current stored document
without saving, advancing the revision, or recording the transaction ID.
Check for `dryRun: true, valid: true` in the result. Compare the returned
revision with your read if the plan assumed a particular document snapshot.

## Document shape

`getWebDocument` returns `{ status: "ready", revision, document }`.

```ts
document = {
  model: 'web', schemaVersion: 3, id, name,
  nodes: Record<id, WebNode>,      // flat, keyed by id
  roots: id[],                     // top-level nodes
  stylesheets: Record<id, WebStyleSheet>,
  stylesheetOrder: id[],           // cascade order
  components: Record<id, WebComponent>,
  instances: Record<id, WebInstance>,
  metadata: { page?: { width, height }, pageOneName?, stageColors?, ... }
}
```

A new design is empty: no roots, no stylesheets. Its first node must have
`parentId: null`.

## Nodes

```ts
type WebNode =
  | { id, kind: 'element', namespace: 'html' | 'svg', tag, parentId, order,
      attributes: Record<string, string>, styles: Record<string, string> }
  | { id, kind: 'text', text, parentId, order }
```

- `parentId: null` makes a root. Otherwise the parent must be an element.
- `order` is a sortable number among siblings. Space siblings by 1024 so later
  inserts can use midpoints or `node.move`.
- `styles` are inline declarations by property name: kebab-case
  (`background-color`) or custom (`--accent`). Values must not contain
  `</style`, `<script`, `<!--`, `expression(`, `-moz-binding`, or a
  `javascript:` url.
- `attributes`: any name matching `[a-z_:][a-z0-9:._-]*` except `style`,
  `srcdoc`, `data-sheet-node`, and anything starting with `on`. Attributes
  `src`, `href`, `action`, `formaction`, `poster`, `xlink:href` must be `#…`,
  `/…`, `http(s)://`, `mailto:`, `tel:`, or a base64 `data:image/(avif|gif|jpeg|png|webp)`.
- Use `class` to attach stylesheet rules. Uploaded assets are `/api/asset/<id>`
  urls (ids from `listAssets`).
- Void tags (`img`, `input`, `br`, `hr`, …) take no children.
- SVG elements use `namespace: 'svg'`, including the children of an `svg`.
- Text is its own node: a `p` with copy is an element plus a child text node.
- `kind` is only `"element"` or `"text"`. The tag name goes in `tag`
  (`{ "kind": "element", "tag": "span", ... }`), never in `kind`.

## Stylesheets and rules

```ts
stylesheet = { id, name, order, rules: Record<id, Rule>, ruleOrder: id[] }
rule = { id, selector, declarations: Record<string,string>,
         conditions: Array<
           { kind: 'media' | 'container' | 'supports', query: string }
           | { kind: 'keyframes', name: string, definition?: string }
         >,
         order }
```

- `ruleOrder` is optional. When omitted it is derived from each rule's `order`
  (then id). When given, it must list every rule id in `rules` exactly once; a
  missing or unknown id is rejected with the ids named.
- Declaration names are lowercase CSS properties (`font-size`), vendor-prefixed
  properties (`-webkit-font-smoothing`), or `--custom-properties`. Values are
  strings under 10,000 characters with no `<style>`, `<script>`, comments,
  `expression()` or `javascript:` URLs.
- Conditions hold the prelude without `@` or braces:
  `{ "kind": "media", "query": "(max-width: 720px)" }`. For
  `@keyframes reveal`, use `{ "kind": "keyframes", "name": "reveal" }`
  with an offset selector such as `from`, `50%`, or `to` on each rule.
- Selectors are ordinary CSS. Rejected: empty or padded selectors, `{ } ; \``,
  `<`, `javascript:`, `expression(`, and `data-sheet-node`. `:root`, `html`, and
  `body` are re-scoped to the design root, so put custom properties on `:root`.
- Later stylesheets in `stylesheetOrder` (then higher rule `order`) win ties,
  like a normal cascade.
- Insert a stylesheet with its rules in one op, or insert an empty one and add
  rules with `rule.insert`.

## Components and instances

```ts
component = { id, name, templateRootIds: id[], stylesheetId: id | null, description? }
```

`component.define` carries the component, its `template` nodes (flat list, root
has `parentId: null`, every other node's parent is inside the template), and an
optional scoped `stylesheet`. Template node ids must be new and unique. Exactly
one template root.

`instance.create` places a live copy with
`{ componentId, parentId, order, id?, rootId?, props?, slots? }`.
`id` identifies the instance record. Use `rootId` when a later operation in
the same transaction needs the root element's ID.
The server clones the template into live nodes and records `bindings`
(live id → template id). Live ids are `<instance root id>-<template id>`, so a
later operation in the same transaction can address them.

Props make a component behave like a code component. Declare them with
`component.setProps { id, props }`; each prop is `{ name, kind, … }`:

| `kind` | Fields | Effect |
|---|---|---|
| `text` | `target` (template text node) | The instance's text there; the template text is the default |
| `variant` | `options`, `default` | Sets `data-<name>` on the root; style each option with rules such as `[data-size="lg"]` in the component stylesheet |
| `boolean` | `default`, `target?` | `false` hides `target` |
| `attribute` | `target`, `attribute` | Sets that attribute (an `src`, an `href`) |
| `slot` | `target` (template element) | That element's children belong to each instance and edit freely; name the main slot `children` |

Names are camelCase identifiers; `key`, `ref`, `style` and `class` are
reserved. Set values with `instance.create` `props: { label: "Buy", size: "lg",
featured: true }` and `slots: { children: [WebNode…] }` (parentless nodes go
in the slot), or later with `instance.setProps { instanceId, props: { size:
"sm", label: null } }` (`null` returns to the default).

Overrides diverge one bound node from its template:

```json
{ "type": "instance.setOverride", "instanceId": "inst_1", "id": "<live node id>",
  "override": { "kind": "text", "text": "Buy now" } }
```

`override.kind` is `text` (`text`), `attributes` (`attributes`, `null` removes
one, plus optional `properties`), or `custom-properties` (`properties`,
`null` removes one). Preserve existing override keys when adding a field.

## Operations

| Operation | Payload |
|---|---|
| `page.resize` | `width`, `height` (1–100000 px) |
| `page.reset` | none |
| `page.setName` | `name`, string or `null` to restore the Page 1 default |
| `page.setStage` | `pageId` (named page root or `null` for Page 1), `color` (CSS color string or `null` to clear) |
| `node.insert` | `node` (full `WebNode`; id must be new) |
| `node.patch` | `id`, `patch`: element `{ kind:'element', tag?, attributes?, styles? }` or text `{ kind:'text', text }`. A `null` value deletes that key |
| `node.move` | `id`, `parentId`, `order` |
| `node.delete` | `id` (removes the subtree) |
| `interaction.set` | `id` of source element, `interactions` (full list; `[]` clears it) |
| `interaction.add` / `interaction.update` | `id` of source element, `interaction` (update matches its existing interaction ID) |
| `interaction.remove` | `id` of source element, `interactionId` |
| `stylesheet.insert` | `stylesheet` |
| `stylesheet.patch` | `id`, `patch: { name?, order? }` |
| `stylesheet.delete` | `id` |
| `rule.insert` | `stylesheetId`, `rule` |
| `rule.patch` | `stylesheetId`, `id`, `patch: { selector?, declarations?, conditions? }`; `null` declaration deletes it |
| `rule.move` | `stylesheetId`, `id`, `order` |
| `rule.delete` | `stylesheetId`, `id` |
| `component.define` | `component`, `template`, `stylesheet?` |
| `component.rename` | `id`, `name` |
| `component.setProps` | `id`, `props` (the full list; see above) |
| `component.delete` | `id`. Rejected while any instance exists; `instance.delete` them first |
| `instance.create` | `componentId`, `parentId`, `order`, `id?`, `rootId?`, `props?`, `slots?` |
| `instance.setProps` | `instanceId`, `props` (`null` resets one) |
| `instance.delete` | `id` |
| `instance.setOverride` / `instance.clearOverride` | `instanceId`, `id` (+ `override`) |

The model provides undo inverses. `instance.restore` is used for replaying
an inverse; author `instance.create` for new instances. See the
[prototype schema](prototypes.md#interaction-schema) for trigger and action
fields.

Ordering matters inside one transaction: insert a parent before its children,
and a stylesheet before its rules.

## Validation limits

- Up to 25,000 nodes per document.
- Patching a node that is bound to a component instance is rejected: edit the
  template or use `instance.setOverride`.
- Inserting under a bound node is rejected; insert into the template instead
  and the change propagates to every instance. Slot elements are the
  exception: insert into an instance's slot freely.
- Ids: `[A-Za-z0-9:_-]`, 1–200 chars, unique per kind.
- Rule selector, condition query, and style value length are capped; long
  values are rejected with the offending key in the message.

## Pages and layer names

A design holds any number of pages. A page is a root element with a
`data-sheet-page` attribute (its value is the page name) whose own `width`,
`height` and `background` styles are the canvas. Its descendants are that page's
layers; no page can see or select another's content. Page 1 is the original
unnamed page: roots without the attribute. It is always listed first, starts
empty, and has no size or edge of its own; its roots are top-level frames
placed with `position: absolute`, `left` and `top`. Pages made in the editor are
open the same way (`overflow: visible`, transparent); pages made by `createPage`
are bounded, painted artboards.

- `createPage { designId, draftId?, name?, width?, height?, background? }`
  returns `pageId`, the page root node id.
- `listPages { designId, draftId? }` returns `[{ pageId, name, width, height }]`;
  `pageId: null` is the original page.
- Use `pageId` as `parentId` for `node.insert`, or pass it as `pageId` to
  `insertIcon` / `insertShader`, and as `rootId` to `getWebScreenshot` and
  `exportDesign` to capture one page.
- Page 1 has no root node, so two document fields hold what a node would. The
  name of Page 1 is `metadata.pageOneName`, set by the operation
  `{ "type": "page.setName", "name": "Landing" }` (`null` clears it). The colour
  behind a page's frames is `metadata.stageColors`, set by
  `{ "type": "page.setStage", "pageId": null, "color": "#272727" }`, where
  `pageId: null` is Page 1 and `color` is `#rrggbb` (`null` clears it).
  `listPages` returns both: the name, and `stageColor`. Exports carry the
  colour: Page 1's becomes the body background of the HTML export and the ground
  of a whole-document screenshot, and a named open page's paints that page when
  you capture it by `rootId`. A screenshot of one frame shows the frame alone.
- Rename: `node.patch` the root's `data-sheet-page`. Resize: `node.patch` its
  `width`/`height` styles (`page.resize` is only for the original page). Resize to correct one design's size, never to fit several variants side by side; variants are separate top-level frames on Page 1.
  Delete a named page with an authorized `node.delete` of its `pageId`.
  Use the desktop page menu for Page 1 promotion.

Layer names come from `data-name`. Without it the editor shows: the icon or
shader label, a text element's own text, otherwise the kind: Frame, Image, SVG,
Path, Link, Button, Input. Set it with `node.patch`
`{ "kind": "element", "attributes": { "data-name": "Hero" } }` or at insert time.

## Icons and shaders

Prefer dedicated tools over hand-built nodes.

- `searchIcons { query, library?, limit? }` then
  `insertIcon { designId, draftId?, library, name, parentId?, color?, size?, strokeWidth? }`
  inserts a validated `svg` node tagged `data-icon-library` / `data-icon-name`.
  Restyle with `styleIcon { designId, nodeId, color?, size?, strokeWidth? }`.
- `listShaders` returns every Paper shader with each param's type, range or
  options, and default. `insertShader { designId, draftId?, shader, parentId?,
  left?, top?, width?, height?, params? }` inserts a `div` tagged `data-shader` /
  `data-shader-params`; with no `parentId` it is a free-positioned top-level object. `styleShader { designId, nodeId, width?, height?, params? }`
  merges params over the current ones. Out-of-range numbers are clamped and
  unknown keys dropped. Params: numbers (`speed`, `distortion`, …), a `colors`
  list of up to 10 CSS colors, single `colorBack`, and enums such as
  `grain-gradient`'s `shape`.
- Both tools default `parentId` to the first root, return the new `nodeId`, and
  write through the same transaction path as `applyWebTransaction`, so they bump
  the revision. Re-read before your next `applyWebTransaction`.
