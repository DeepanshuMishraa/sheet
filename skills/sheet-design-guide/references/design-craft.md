# Composition and review in Sheet

## Establish the frame

Decide which action or piece of information the user should notice first.
Give it a clear place in the frame before adding supporting content. In an
existing design, compare neighboring frames and reuse their type, spacing,
colors, and interaction patterns where they fit the task.

Use `listVariables` to read the design's palette and scale. Tie recurring
values to those variables so a designer can adjust them in one place. Use the
same component for repeated elements with the same structure. Give each
instance its content through props or slots.

## Lay out for the content

Set the outer dimensions with `createFrame`. Inside the frame, use flexbox for
groups that run along one axis and grid when rows and columns need to align.
Keep a readable order in the layer tree. Position an element absolutely when
its role depends on an overlap or a specific anchor.

Choose column widths and wrapping rules using the real labels and text.
Exercise responsive rules at the intended frame widths, including a size where
the layout changes. Check that long labels remain legible, controls stay
reachable, and the frame stays free of horizontal overflow.

## Give elements distinct roles

Use size, weight, and spacing to distinguish the title, section labels, body
text, and supporting details. Keep related items close together. Give repeated
rows the same alignment and give separate sections enough space to read as
separate groups.

Reserve high-contrast accents for actions or states that need attention. Check
text and controls against their actual background, including images and
shaders. Use a text label or icon when color carries meaning. Keep buttons and
links recognizable across their default, hover, and focus-visible styles.

If a design uses CSS motion, check the resting composition and the state
change independently. Use the inspector's Play control to review motion in
the editor and include a reduced-motion style.

## Inspect the result

Capture the frame with `getWebScreenshot` using its node ID as `rootId`.
At each required size, check:

- The first thing you see matches the purpose of the frame.
- Copy wraps without cropping and controls remain easy to find.
- Visible gaps and alignments reflect the content groups.
- Text, icons, and controls are readable over their backgrounds.
- Repeated elements look related and their variants are easy to tell apart.

For hover or focus styling, inspect the authored rules in `getWebCSS`. For
missing content or incorrect component bindings, read the relevant subtree
with `getWebDocument`. Keep edits to the affected nodes or stylesheet rules
and compare a fresh capture with the previous one.
