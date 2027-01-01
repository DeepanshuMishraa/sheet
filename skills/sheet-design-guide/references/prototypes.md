# Prototypes and Play

Use Sheet's interaction records for navigation and state changes. Authored CSS
handles visual states and animation. Route operation names through the
[tool mapping](mcp-tools.md#tool-mapping).

## Wire a flow

1. Create one frame per screen. Give each a stable name and keep the returned
   `frameId`. A navigation destination must be a top-level frame on Page 1
   or a direct child of a named page. A page wrapper or a layer nested inside
   a frame is not a navigation destination.
2. Add real controls inside the frames. Use buttons for actions, links for
   navigation, and labeled form inputs. Keep the controls inside the device's
   safe area.
3. Read the source element with `getWebDocument` scoped by `rootId`. Existing
   bindings are encoded as JSON in `attributes["data-sheet-interactions"]`.
   Inspect them, but edit through interaction tools. Use `setInteractions`
   to replace the complete list on one element. Send `[]` to clear it. Use
   `interaction.add`, `interaction.update`, or `interaction.remove` in a
   transaction when another binding on the element must survive.
4. Include the revision you read when relying on
   compare-and-swap. A convenience call can return `applied: false` with no
   error when the requested list already matches.

Call `edit` with these arguments to open the details frame on click:

```json
{
  "op": "setInteractions",
  "designId": "design_demo",
  "nodeId": "button_start",
  "expectedRevision": 12,
  "interactions": [
    {
      "id": "open-details",
      "trigger": { "kind": "click" },
      "action": {
        "kind": "navigate",
        "frame": "frame_details",
        "transition": "slide"
      }
    }
  ]
}
```

Use the live button's **element** ID, not its text child. Read back the
binding and verify the destination frame exists in the same design. For a
round trip, put a `click` → `{"kind":"back"}` binding on the return control.
If someone can start directly on the detail screen, provide a destination
that doesn't depend on prior history.

## Interaction schema

Each binding is `{ id, trigger: { kind, ... }, action: { kind, ... } }`.
The trigger and action reject unknown fields. A source element can hold up to
64 bindings and 320,000 bytes of encoded JSON. IDs are unique on that element,
nonempty, and at most 160 bytes without whitespace or control characters.

| Trigger `kind` | Extra fields |
|---|---|
| `click`, `hoverIn`, `hoverOut`, `press`, `release` | None |
| `focus`, `blur`, `scrollInto`, `contextMenu` | None |
| `keyDown` | `key` (nonempty key name up to 64 bytes, such as `Enter`, `Tab`, `ArrowDown`, `,`, `k`), optional `modifiers` array of unique `meta`, `ctrl`, `alt`, `shift`. When `modifiers` is omitted or empty, matching requires no `meta`/`ctrl`/`alt` modifiers (and no `shift` for non-printable/multi-character keys like `Tab`), so bare shortcuts coexist cleanly with modified chords while shifted characters like `?` still match |
| `afterDelay` | `ms`, integer from 0 to 3,600,000 |
| `longPress` | Optional `ms`, integer from 1 to 60,000 (defaults to 500) |
| `swipe` | `direction` of `left`, `right`, `up`, or `down`; optional `edge` of `left`, `right`, `top`, or `bottom`. Browser Play and exported code apply axis-appropriate `touch-action` (`pan-y`, `pan-x`, or `none`) on swipe-bound elements so touch swipes are not hijacked by browser scroll |
| `crown` | `direction` of `up` or `down` (driven by vertical scroll wheel detents) |

| Action `kind` | Extra fields and constraints |
|---|---|
| `navigate` | `frame`, optional `transition` of `instant` (default), `dissolve`, `slide`, or `push` |
| `back` | None. Uses the current session's navigation history |
| `setAttribute` | `target`, `name`, `value`. Use a string up to 4,096 bytes or `null` to remove the attribute. Supports `data-*`, `aria-*`, `open`, `hidden`, `checked`, `disabled`, and `value`. `data-sheet-*` and event handlers are reserved |
| `setVariant` | `instance` is the live instance **root node ID**, `prop` is a declared variant, and `value` is an existing option |
| `toggleClass` | `target`, `class` (one class name) |
| `setVariableMode` | `mode`, a single mode name. Define its variables with `setVariables` |
| `playAnimation` | `target`, `name`. Author matching `@keyframes` so the animation can play |
| `openUrl` | `url` with `https://`, `http://`, or `mailto:`. Use a user gesture for reliable browser activation |
| `scrollTo` | `target`. Put overflow content in a scrollable container |

Node targets must exist in the same target document. Class, mode, and
animation names are single tokens. To style an expanded disclosure, set a
state attribute and author a matching selector. Put state styles and reduced
motion rules in the stylesheet. Interaction records are persisted with the
source element, while the changes they make in Play are temporary.

## Try the result

- **Resizable desktop windows:** pass `resizeConstraints: { min: { width, height }, default: { width, height }, max?: { width, height } }` on `createFrame` or `writeHtml` (with `preset`). In maximized native Play and Browser Play, drag the right or bottom window edge (or corner) to test `@container` and responsive pane reflows live without mutating the saved frame.
- **Watch preview mode:** Apple Watch presets (and `device: "watch"` in `getPlayUrl` / Browser Play) render inside a Watch bezel mask with scroll-wheel Digital Crown simulation (driving `crown` triggers or vertical scroll) and an **Always-On** dimmed toggle (`data-sheet-always-on="true"`).
- **Terminal / TUI mode:** `Terminal` presets (`80×24`, `100×30`, `120×40`, `160×48`, or `device: "terminal"`) run in keyboard-only Play mode (ignoring pointer clicks, hover, and scroll wheel) and show a live pressed-key HUD of recent key chords. If the terminal frame binds `keyDown: "Escape"`, Escape runs that binding and records `Esc` in the HUD; when unbound, Escape returns to the canvas.
- In Sheet, use **Live** to try any playable frame directly on the canvas.
  Click a control or the frame label. Use the expand arrows above the active
  frame to focus it. In **Design**, select an interactive layer or frame to
  reveal the same arrows. Try pointer input, Tab traversal,
  focus, disabled states, timed actions, back navigation, and scroll triggers.
  Check the supplied frame size and relevant preview sizes. Phone uses the
  selected preset’s proportions at the frame width and scrolls vertically.
  Check that the first controls clear the status bar and the last action is
  reachable. For a phone-sized frame without a preset, Play uses iPhone
  proportions. Tablet is 820 × 1180 and Desktop is 1440 × 900.
  Press Escape to return from a maximized frame. Switch to Design to end
  the session and resume editing.
- In a maximized frame, open **Browser previews** for **Open in browser** or
  **Compare**. Compare puts a native capture next to the browser rendering.
  Browser Play uses a signed loopback URL and refreshes as the design is saved.
  Don't publish that URL. Share the design ID or `openUrl` when returned.
- Use `getPlayState { designId }` to observe native Play in the focused Sheet
  editor. It returns `{ playing, state }`; when playing, the state identifies
  the design, current frame, hovered node, and focused node. It cannot
  start Play, drive input, or inspect a browser tab.
- Use `getInteractionGraph { designId, rootId?, includeImplicit?, includeHidden?, includeUnbound? }`
  (via `inspect`) to audit the effective prototype graph across both explicit
  `data-sheet-interactions` records and built-in ARIA/`data-state` controls
  (`tabs`, `accordions`, `popovers`, `dialogs`, `switches`, `radios`,
  `checkboxes`, `comboboxes`, `tooltips`). It reuses Sheet's nearest-ancestor
  `aria-controls` scoping and `!authored(event.target)` precedence, reporting
  errors (dangling `aria-controls`, invalid or non-top-level `navigate`
  targets, invalid `data-state` values outside `open/closed`,
  `checked/unchecked`, `on/off`, `active/inactive`, and explicit `click`
  bindings shadowing built-in controls) and warnings (unreachable `hidden`
  subtrees, `data-side` popovers missing inline `position: absolute`, static
  items inside `role="tablist"`, and unbound `<button>` controls in playable
  frames). Add `data-sheet-static` to opt an intentionally decorative button or
  subtree out of unbound-control warnings. Error-level checks also appear
  inline in `writeHtml` and `setInteractions` `warnings`.
- Use `explorePlay { designId, rootId?, maxStates?, maxDepth?, inputs?, device?, contactSheet? }`
  (via `inspect`) to run Sheet's headless Play explorer across both explicit
  `data-sheet-interactions` and built-in ARIA/`data-state` controls without an
  external browser. It deduplicates structurally equivalent states, bounds
  exploration (`maxStates` 1–64 default 24, `maxDepth` 1–16 default 6,
  reporting `summary.truncated`), returns each discovered state's shortest
  reproducible `path`, checks
  Taffy `overflowingNodes` per state, and flags `deadControls`,
  `noOpInteractions`, `hiddenNeverShown` subtrees, `navigationTraps`, and
  `unreachableFrames`. Pass `contactSheet: true` for a single labeled PNG grid
  rendered by Sheet's native pipeline. Check `summary.truncated` and the
  `inputs` filter before acting on a warning. A frame, panel or exit that the
  search missed may still be reachable outside the paths it tried. When the
  budget is tight, the explorer reserves room for follow-up actions and may
  skip purely visual hover and focus states. Use `inputs: ["hover"]` for
  controls available immediately. Include prerequisite inputs too. For example,
  use `inputs: ["click", "hover"]` when a click opens the panel containing the
  hover target, or omit `inputs` to explore all supported input types.
  Replay a **nonempty** path as `steps` on the same design revision with the
  same `rootId` and `device`. The initial state has an empty path and needs
  no replay.
- Use `runPlayTrace { designId, steps, rootId?, device?, contactSheet? }` (via
  `inspect`) to execute a deterministic sequence of Play steps: `click` (by
  `nodeId`, `#id`, or semantic `{ role, name }`), `hover`, `key` (with
  `modifiers`), `contextMenu`, `longPress`, `swipe` (`direction`, `edge?`),
  `crown` (`direction`, `steps?`), `setMode`, `resize` (`width`, `height`,
  clamped to `resizeConstraints`), and `advanceTime` (`ms`, deterministic
  virtual clock for `afterDelay`). Each step reports `effect` (`"changed"` or
  `"noop"`), `changedAttributes`, `changedTexts`, `shownNodes`, `hiddenNodes`,
  `navigatedTo`, `focusedNode`, `overflowingNodes`, and side effects.
  Check `overflowIncomplete` for missing measurements or more than 20 edge crossings.
  If a frame has no layout box, `overflowError` explains why that measurement is missing.
  Other steps and states are still returned.
- Both operations include at most 24 tiles in a `contactSheet`, including
  the initial state. Check `contactSheet.tilesOmitted` and each tile's
  `rendered`, `complete` and `skippedImages` fields. A trace also honors
  `capture: true` on the first 16 steps requesting individual PNGs.
  `captures[].contentIndex` maps successful images to MCP content blocks.
  `omittedCaptureSteps` lists skipped zero-based step indices. Check `error`
  if a requested image has no content index.
- `getWebScreenshot` captures the authored default state. Use `explorePlay`
  and `runPlayTrace` to verify interactions natively.
- Check generated HTML or React in the actual delivery format. The browser and
  native renderer can differ. Recheck component interactions in the exported
  code, especially nested interactive instances.
