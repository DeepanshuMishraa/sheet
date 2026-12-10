# Sheet UX review (designer pass)

December 2026, branch `feat/native-roadmap` (PR #5), debug build, a copy of the real database.
I drove the app by hand (macOS window) and with headless scripts
(`target/debug/sheet --scene editor --script … --snap …`). The question was whether a working
designer could leave Paper or Figma for this today. Not yet. The list below is ordered by how
fast it would make someone give up.

Each item says what I saw, why it hurts, and what "fixed" looks like.

---

## P0: blocks use

### 1. Pressing Play quits the app
- Repro (twice, in the real window): open `system`, click the `Desktop · 1440` frame label, click
  **Play** in the bar above it. The process exits with code 0. Nothing in stderr, no crash
  report, no panic.
- Headless with the same steps (`--script` clicking `layer/element_c24baa…` then `prototype/play`)
  does **not** exit and shows the Play bar. So the cause is in the windowed path only (live
  player threads, scene clips, 3D/glass surfaces, the native window, haptics…), not in
  `Editor::start_prototype` itself.
- The top-priority feature kills the app and loses unsaved state. Fix it before anything else.
  Add a test, or at least a windowed smoke script, that enters and leaves Play.

### 2. The right panel only exists when something is selected
- With nothing selected there is no inspector at all, so **Comments, History and Export can't be
  reached**. Select something and the panel slides in, and the canvas shrinks from ~1270px to
  ~1005px wide. Deselect and it jumps back. Every click moves the canvas under the cursor.
- Fix: the right panel is always there (Figma and Paper both do this). With no selection it shows
  page/canvas settings (background, variables, export of the page) and the Comments/History/
  Export tabs keep working. The canvas width never changes on selection.

### 3. Frame labels collide, and clicks select the wrong thing
- Top-level nodes sit stacked under the Desktop frame (`Daymark app window`, `Capture it`, `div`).
  Their canvas labels draw over each other ("Deskt… app window").
- Clicking the `Desktop · 1440` label selected **Daymark app window**, which sits hidden behind
  it (headless repro with the label key).
- Fix: labels avoid each other (truncate, or hide the lower one when overlapping, like Figma). The
  label hit test picks the frame that owns the visible label. Consider warning on top-level nodes
  hidden fully under a frame.

---

## P1: Play

4. **The bar above the selected frame is five equal words**: `Play Browser React Compare Device`.
   No icon, no primary action, developer words ("React", "Browser", "Compare"). It also covers
   the frame's own name label.
   Fix: one primary `▶ Play` pill (icon + label, accent), and a `⋯` or chevron menu for Open in
   browser, Run as React, Compare, Device. Put it next to the frame name, not on top of it.
5. **Play doesn't present the design.** After Play the camera stays at 21%, where nothing is
   clickable at a real size. Layers, inspector, toolbar and the rest of the canvas (dimmed)
   stay. While Play runs the bar shows `Restart Hotspots Stop Frame size Browser Compare`.
   Fix: Play fits the frame to the viewport at 100% (or fit if larger), hides or collapses side
   panels, and shows a small floating bar (Restart, Hotspots, Device, Exit) with `Esc` to leave.
   Restore the camera and panels on exit (the code already stores `original`).
6. Hotspots: showing a border on every focusable node at once is noisy. Flash them when the user
   clicks a dead area, like Figma prototypes do.

## P1: comments (the feature the tweet called primitive)

7. **The composer is in the sidebar**, labelled `Comment on Desktop · 1440`. Claude, Cursor and
   Figma all put the composer at the pin, on the canvas. Fix: `C`, click (or drag a region) on the
   canvas, the composer opens at that point, `⌘↩` posts. The sidebar is just the thread list.
8. `Post and assign` doesn't say who it assigns to. There's no agent picker in view. Fix: a split
   button `Send to Claude ▾` that lists connected agents (presence already knows them), with the
   last choice remembered.
9. `Resolved 0` as a button and `All pages` as a chip read as status text, not controls. Fix: a
   segmented `Open · Resolved` filter with counts, and a page filter dropdown.
10. An empty state that teaches: "Press C and click anywhere to leave feedback. Assign it to an
    agent and review the fix before it lands."

## P1: inspector

11. **Variables sit at the top of the Design tab**, above the selection header, and push every
    property down. Move them to a page-level section (shown when nothing is selected) or a
    separate tab.
12. A plain frame shows **Brightness 187%** under Effects. Either the design really has
    `filter: brightness(1.87)` (then the canvas isn't showing it), or `effect_amount` misreads the
    value. Check `inspector.rs:1287` against the node's real `filter`.
13. `Blending` holds only Opacity. Add blend mode (the CSS has `mix-blend-mode`) or rename the
    section.
14. **Liquid Glass** is a bare text dropdown at the very bottom, under Effects (`None, Regular,
    Clear, Tinted, Dark, Frosted`). It opens over the controls above it. For the headline material
    it should be a visible section near Fill with preset swatches that preview the glass, then
    frost, refraction, tint and rim sliders right there.
15. Numeric fields have no accessible names (the debug log warns for X, Y, W, H, radius, fill…).
    Give each field its label.

## P1: layers and components

16. Expanding a frame expands its **whole subtree**. Opening `Tablet · 820` dumped ~90 rows.
    Expand one level, and alt-click to expand all (Figma's behaviour).
17. Layer names are raw tags: `div`, `a`, `nav`, `svg`, `h1`, `Rectangle`. Designers read these as
    noise. Name from content or role when there is no name (text content for text, `Link: Try
    Daymark`, `Nav`, `Icon`), and keep the tag as a dim suffix.
18. Text rows show a literal `T` glyph and the content (`T ✓`, `T ↓`). Use a proper text icon and
    the text.
19. The Components list is pinned under the layers and shows duplicate names (`Capture it` twice,
    `div`). Move components to the Assets tab (where people look for them), and warn on duplicate
    or tag-only component names.

## P2: toolbar, menus, home

20. **No way in for 3D, splats or glass from the toolbar.** The toolbar has Select, Hand, Frame,
    Rectangle, Pen, Text, Images, Icons, Shaders, Comment. New features nobody can find don't
    exist. Add an Insert menu (`+` or `⇧I`) with 3D model, Splat, Glass, Shader, Image, Icon.
21. Images, Icons and Shaders appear twice: as icon-only toolbar buttons and as icon-only left
    tabs. Pick one place. Give the left tabs text labels or tooltips that show on hover.
22. **The native menu bar is File, Edit, Window only.** File holds New Design, Import Figma Link,
    Import Figma File. Missing: Export, Import from Paper, Close tab, Save version; a View menu
    (zoom to fit/selection/100%, rulers, pixel grid, show/hide UI, Play); Object/Arrange (group,
    frame selection, align, bring forward); Help (shortcuts, docs, report a bug). Designers find
    commands through menus first.
23. **Import from Paper is hidden inside the Export tab**, Figma import is only in the File menu,
    and the home screen has no import at all. Put `Import…` (Figma link, .fig, Paper, HTML) on the
    home screen next to New design, and in File.
24. Home: the light/dark control is two identical-looking sun icons. Use sun and moon, or a single
    toggle. There's no visible way to the Archived view, and no sort or list view.
25. `Commit` (bright blue, the loudest button on screen) and the `Main` branch pill are git words.
    Designers say "Save version" and "Drafts". Keep the model, change the words, and drop the
    accent unless there are unsaved changes.

## P2: export

26. Format mixes raster and code (`PNG JPG HTML TSX JSX JSON`) in one segmented control, with
    Scale shown even when it doesn't apply. Split them: Image (PNG, JPG, SVG, PDF with scale) and
    Code (HTML, React, JSON).
27. No SVG or PDF export, and no per-layer export presets (Figma's "Export" section on a layer:
    `2x PNG`, suffix). Add at least SVG and per-selection presets.
28. No preview of what will be exported.

## P2: canvas details

29. A red crossed-out icon floats near `Small mobile · 320` (likely the `svg` layer failing to
    render or a broken image). Find out what it is. A broken asset should say so in the layer and
    the inspector, not as a mystery glyph.
30. Frame labels truncate at the frame width (`Small mobil…`, `Closing cal…`) even when there's
    room. Let labels run past narrow frames until they hit the next label.
31. The design opens at 21%. Open on "zoom to fit" of the last viewed area, and remember the
    camera per page.

## Debug noise worth fixing while there

- `rune: unkeyed sibling shift under "root/#0/#1"` on every navigation: key the dynamic siblings.

---

## Not verified

- Typing a comment at a canvas pin, markup tools, batch send: my scripted attempt errored (script
  problem, not confirmed as a product bug). Check these by hand after fixing item 7.
- History tab content (the snapshot didn't capture it cleanly).
- Figma import, 3D and splats in the editor UI: not exercised this pass.

---

## Follow-up (Opus, after Sol's pass)

Items Sol left partial or skipped, now done:

- **1 Play quits**: not a Play bug. The Play bar's controls were bare text, so the accessibility
  tree folded them into one node and shrank from ~500 to ~70 entries; a stale element index then
  pressed the window's close button (the last window, so a clean exit 0). Reproduced on purpose:
  the close button while playing logs `sheet: quitting (Some(User)) while playing a prototype`.
  The controls are now named buttons, and every quit logs its reason.
- **8 Send to agent**: the split button lists connected agents; the choice is now remembered
  across launches (`commentAgent` in settings.json). Delivery to agents is covered by the server
  test around `waitForComments` / `claimComment`.
- **14 Liquid Glass**: each preset swatch renders the real material over a striped backdrop,
  and the applied one is highlighted.
- **15 Accessible names**: quick fields say "X position", "Fill opacity" and so on instead of the
  CSS property; the comment filter and reply, page and component rename, canvas text, text
  content, version name, design name and new CSS declaration fields are named.
- **22 Menus**: View → Rulers (⇧R), Pixel Grid (from 800%), Show/Hide UI (⌘\); Object → Frame
  Selection (⌥⌘G); Help → Sheet Documentation, Report a Bug…. The same items appear in the
  File button off macOS.
- **25 Wording**: Save version, Main design, drafts, "Version n".
- **26 SVG and PDF export**: vector SVG (boxes, borders, gradients, shadows, images, text); PDF
  is a flattened image page.
- **27 Per-layer export**: an Export section in the inspector with scale (1×–3×) and format
  presets, duplicate file-name warning, and one press writing every file to a folder.
- **28 Code preview**: Preview in the Export tab shows the first 60 lines of the HTML/JSX/TSX.
- **31 Camera**: each page's camera is saved per design and restored on the next launch.
