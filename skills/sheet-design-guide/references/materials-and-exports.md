# Materials, assets, and exports

## Liquid Glass

Use `insertGlass` for a new lens and `styleGlass` for an existing box.
Both accept `designId`, optional `draftId`, optional `preset`, `shape`, and
`params`. Insertion accepts `parentId` or `pageId`, dimensions and coordinates.
Styling requires `nodeId`. When inserting or styling inside a draft, read the
draft's returned revision before your next transaction.

| Field | Values |
|---|---|
| `preset` | `regular`, `clear`, `tinted`, `dark`, `frosted`, `none` |
| `shape` | `capsule`, `circle`, `card` |
| `params.frost`, `.refraction`, `.rim`, `.shadow` | Numbers from 0 to 1 |
| `params.depth` | Number from 0 to 80, in CSS px |
| `params.tint` | CSS color |

```json
{
  "designId": "design_demo",
  "parentId": "frame_settings",
  "width": 200,
  "height": 64,
  "preset": "frosted",
  "shape": "capsule",
  "params": { "tint": "#d9e8ff55", "depth": 10, "refraction": 0.45 }
}
```

The material is authored CSS. `--glass` is `regular`, `clear`, or `none`,
and the presets fill out the matching `--glass-*` properties. Set
`border-radius` directly for a custom outline. Put `--glass-group: merge` on
a shared parent when adjacent sibling lenses should join. Matching optics and
compatible paint order are required. Keep text and controls legible over the
intended backdrop. In the Design inspector, select the layer to tune optics
or use **Copy SwiftUI** for an iOS 26 modifier.

Native PNG and JPEG captures draw the lens. SVG uses the tint as a static
fill. HTML and React carry CSS fallbacks for literal glass modes and can add
browser refraction where supported. Inspect the actual browser output when
glass is critical, particularly when a theme or variable controls the mode.

## Assets and 3D scenes

1. Use `listAssets { designId }` for this design's uploads plus shared assets.
   Omit `designId` to inspect the whole library. The ID and media type identify
   what the tool can place. Use `/api/asset/<id>` for local image references.
2. Drop a large file onto the canvas or add it through the app's asset workflow.
   For a small upload, call `upload3dAsset { designId, name, data }`. The name
   supplies the extension and `data` is raw base64. It returns `id`, `url`,
   and `mediaType`. The HTTP request cap is 8 MiB including JSON and base64,
   so the raw file must be smaller than 6 MiB. Uploads are library entries
   until placed, and ownership is at the design level.
3. Use `insertModel` for GLB or self-contained glTF. Use `insertSplat` for
   PLY, SPLAT, or SPZ. Both require `designId` and `assetId`. Optional inputs
   are `draftId`, `parentId`, `pageId`, `width`, `height`, `left`, `top`,
   and `params`. Insert inside a parent for in-flow layout, or give position
   coordinates for a free-positioned layer. Keep GPU costs in mind when
   placing several moving scenes in one frame.
4. Use `style3d { designId, nodeId, params, draftId? }` to update one scene.
   It patches supplied fields, including fields inside `camera`. The MCP
   style tools write node patches. For a bound component layer, edit the
   template or use an instance override when a single occurrence should differ.

```json
{
  "designId": "design_demo",
  "nodeId": "model_hero",
  "params": {
    "camera": { "orbit": [25, 15], "distance": 3.5, "fov": 35 },
    "light": "studio"
  }
}
```

| 3D parameter | Meaning |
|---|---|
| `camera.orbit` | `[azimuth, elevation]` in degrees, bounded to ±360 and ±89 |
| `camera.distance` | 0.1 to 100 |
| `camera.fov` | 10 to 110 degrees |
| `light` | `studio`, `soft`, or `dramatic` |
| `autorotate` | Turns per second, from −2 to 2 |
| `pointBudget` | 1 to 2,000,000 points for a splat |
| `shDegree` | Directional color detail for splats, 0 to 3 and limited by the source |

Use numeric `--3d-orbit-x`, `--3d-orbit-y`, `--3d-distance`, and
`--3d-fov` in CSS for theme or animation overrides. These affect the rendered
camera, including when they override the saved camera values. Orbit in native
Play to verify the scene. Native Play loops the first supported glTF clip,
including supported skin and morph animation. Raster exports are stills.
Large library files live alongside the database, so backups need both
`sheet.db` and its adjacent `assets` directory.

## Pick an export

| Output | Route and behavior |
|---|---|
| PNG / JPG | `getWebScreenshot` for a PNG check, or `exportDesign` with `format: "png"` or `"jpg"`. Use `rootId` for a frame crop. Set `pixelRatio` between 1 and 3 |
| HTML | `exportDesign` with `format: "html"`. Outputs the design as HTML and CSS. Pass `styling: "tailwind"` for utilities |
| React / Tailwind | `exportCode` with `format: "react"` or `"tailwind"`, `language: "tsx"` or `"jsx"`, and optional `rootId`. Or use `exportDesign` with `format: "tsx"` or `"jsx"` and optional `styling` |
| JSON | `exportDesign` with `format: "json"` for the authored model |
| SVG / PDF | Use the native Export inspector. SVG retains supported vector shapes, gradients, images and text; shaders, 3D, blur and glass refraction need a raster capture. PDF is one page with a flattened raster image |

An absolute `path` in an existing folder lets file exports return metadata
instead of embedding the content in the MCP response. For interactive 3D in
HTML or React, export to a path and serve the export and adjacent
`sheet-assets` directory over HTTP. React resolves assets relative to the
exported module. Browser renderers load pinned modules over the network.
Degree-four SPZ sources are supported in native import with reduced
directional detail, but browser export asks for a compatible file or PNG.

Use the Design inspector's **Export** section for per-layer presets. Add one
or more 1×, 2×, or 3× outputs in PNG, JPG, SVG, or PDF. The filename uses the
layer name and preset suffix. Keep names distinct and suffixes free of path
characters. The image in the Export tab is a **Canvas preview**. Inspect the
actual SVG, PDF, or browser output for format-specific differences.

Use `rootId: frameId` for a mobile screen without device chrome. At 3× the
default 402 × 874 screen exports at 1206 × 2622 pixels. Paper shaders render
a still in PNG/JPG, so author a fallback background when delivering HTML.
