# Figma import acceptance checks

Sheet's workspace tests cover the binary clipboard and file envelopes, editable layout and text, linked components, variable modes, the Figma link request flow, and rollback on a failed asset save. The tests use local data, including a simulated API response for the link request.

The optional reference checks use Figma's Auto Layout Playground. Grida publishes both a saved Figma Design file and the same file's Figma REST response. The benchmark uses the local file with embedded images and times decoding, planning, writing to an on-disk Sheet database, and opening the imported page. The geometry check compares editable horizontal auto layouts with positive and negative spacing against the REST bounding boxes. [Figma Auto Layout Playground](https://www.figma.com/community/file/784448220678228461) · [Grida fixture sources](https://github.com/gridaco/grida/tree/10a4962da038357e6639a278ad182a7129dcfa4c/fixtures/test-fig/community)

Run from `apps/native`.

```sh
figma_reference_dir=$(mktemp -d)
figma_reference_rev=10a4962da038357e6639a278ad182a7129dcfa4c
figma_reference_name=784448220678228461-figma-auto-layout-playground

curl -fsSL "https://media.githubusercontent.com/media/gridaco/grida/$figma_reference_rev/fixtures/test-fig/community/$figma_reference_name.fig" \
  -o "$figma_reference_dir/playground.fig"
curl -fsSL "https://raw.githubusercontent.com/gridaco/grida/$figma_reference_rev/fixtures/test-figma/community/$figma_reference_name.zip" \
  -o "$figma_reference_dir/reference.zip"
unzip -p "$figma_reference_dir/reference.zip" "$figma_reference_name/document.json" \
  > "$figma_reference_dir/document.json"

SHEET_TEST_FIGMA_LARGE_FILE="$figma_reference_dir/playground.fig" \
SHEET_TEST_FIGMA_REST_FILE="$figma_reference_dir/document.json" \
  cargo test --workspace --locked figma_reference -- --ignored --nocapture --test-threads=1
```

The binary archive is 22,917,482 bytes and contains 222 image entries. The matching REST response lists 1,947 frames and 1,663 auto-layout layers. The benchmark requires at least 50 editable flex layers, image fills backed by saved asset rows, and completion in under 10 seconds. The geometry check allows up to 1 CSS pixel of error in the tested frame widths and child x, y, and width measurements. The [native guide](../../README.md) also describes a separate rendered-PNG comparison against a Figma thumbnail.

A local macOS arm64 run imported 8,681 Figma layers in 3.25 seconds, including 331 ms of decoding. The saved design contained 17,571 nodes, 1,729 flex elements, and 225 layers with image fills. SQLite recorded all 221 decoded assets, totalling 21,862,800 bytes. The negative-spacing card deck measured 496 × 240 px and the positive-spacing card set measured 704 × 208 px, matching their reference dimensions. Across their eight children, the largest measured x, y, or width difference rounded to 0.00 px. The import retained 70 component definitions and 303 linked instances.
