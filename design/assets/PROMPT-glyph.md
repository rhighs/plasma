# supercode glyph — image generation brief

Use case: logo-brand
Asset type: logo glyph source render for a terminal coding agent; this render is a master that will be vectorized, so geometry matters more than finish
Input images: Image 1: STYLE REFERENCE ONLY. It is a sibling brand's mark. Copy its construction language; do NOT copy its shape.

## Primary request

Generate the logo mark for **supercode**: the terminal prompt symbol `>_` — a right-pointing
chevron plus a detached underscore bar — built as a solid 3D isometric extrusion of thick
rectangular beams.

## Geometry (this is the whole mark; follow it exactly)

Two separate pieces, both extruded rectangular beams with hard square-cut ends:

1. **Chevron `>`** — two straight beams of equal thickness meeting at a sharp mitered point
   on the right, forming a `>` (greater-than) arrowhead. One beam runs from upper-left down
   to the point; the other runs from the point back down-left to lower-left. They meet at a
   single crisp vertical seam at the right vertex. The chevron's opening faces left.
2. **Underscore `_`** — one short horizontal beam, detached, sitting to the lower-right,
   roughly beneath and slightly right of the chevron's vertex.

Both pieces share one isometric projection and one beam thickness.

## Rendering language (match Image 1)

- True isometric / axonometric projection, no perspective convergence.
- Each beam shows two visible faces: the **front/left faces are solid black**, the
  **top faces are white**, separated by a **thin crisp black outline** on every edge.
- Flat matte fill. Hard edges. No gradients, no shading ramps, no soft shadows.
- Uniform beam thickness across both pieces; the underscore beam is noticeably shorter than
  the chevron beams.
- White (paper) background, clean and empty.

## Composition / framing

- Square canvas, mark centered, generous even margins on all four sides.
- The mark fills roughly 60–70% of the frame; nothing clipped at the edges.

## Color palette

Pure black `#000000` and pure white `#FFFFFF` only.

## Text (verbatim)

None.

## Constraints

- The two pieces must be unmistakably a `>` and a `_`, readable at 32 px.
- Isometric angle must be consistent between the chevron and the underscore.
- Keep the thin black edge outlines — they are part of the mark.

## Avoid

letters, words, typography, watermark, signature, drop shadows, cast shadows, gradients,
glossy highlights, reflections, bevels, chamfers, rounded corners, perspective distortion,
3D camera depth of field, background texture, background clutter, color.

## Deliverable

Copy the final PNG to `design/assets/supercode-glyph-source.png` (square, at least 1024 px).
Report the path and the prompt used.
