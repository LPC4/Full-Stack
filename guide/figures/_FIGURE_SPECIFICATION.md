# Guide figure specification

## Technical notebook

Each drawing answers one question. Use the same example as the adjacent lesson. Show where a
value moves, what changes, or how the parts fit together. Keep the explanation in the prose.

- Use Excalifont for headings and short notes. Use Cascadia for machine values, offsets,
  instructions, register names and source code. Start with 28 units for a heading, 20 for a
  label and 18 for a note. Leave space around text, especially inside a byte or register.
- Use square corners for storage. Leave inactive cells unfilled or use a pale solid tint.
  Reserve hatching for a region that needs a distinct texture. Give unused gaps two dashed
  sides. Label the direction of increasing addresses.
- Use blue for the primary path and a warm accent for a contrasting path. Pair each with a
  label, position or arrow direction so the illustration also works in grayscale. Use outlined
  triangle arrowheads. Keep labels clear of lines.
- Use dark ink on white and light ink on navy. The two scene backgrounds are `#ffffff` and
  `#0d1117`. Export transparent SVGs so the page supplies the background.

## Export and review

Chapter openers use a separate illustration and a linked stack of chapters. Keep text for
the chapter labels and number in the generated HTML. The shared page and bookmark frames
are 268 by 84 units. Both align their connector at the same point. On narrow screens the
stack sits above the illustration. The introductory laptop scales to fit the column.

1. Save editable masters in `scenes/<id>.excalidraw` and `scenes/<id>.dark.excalidraw`.
   Match text, line breaks, element positions and frame bounds in both themes.
2. Export each theme directly, with fonts embedded and automatic dark mode off. Export the
   named frame where present, without its outline or name. Otherwise allow 16 units of padding.
   Keep the main column centred when adding notes on one side.
3. Keep the native viewBox. Multiply each viewBox dimension by `0.75 / 1.9` for the SVG width
   and height. Both exports must have identical dimensions. The Guide applies the 1.9 factor.
4. Save `<id>.svg` and `<id>.dark.svg` beside this file. Link the light filename from the
   lesson with alternative text that explains the relationship or result.
5. Build the Guide. Check both themes at desktop and phone widths, including keyboard scrolling
   for wide figures. Check light print output. Verify the values against the example and check
   for clipped glyphs, crossed labels and reversed arrows.
