/**
 * The textures behind a box that shows a status, a tile among them: dots for
 * gray, waves for amber, and zig-zags for red, so a status reads without
 * relying on color alone. This module reads nothing from the environment, so
 * a browser test can lay a box out with these rules.
 */

import { TEXTURE_ALPHA, TEXTURE_WIDTH } from "./palette.ts";
import { statusLayer } from "./theme.ts";
import type { Status } from "./types.ts";

// A texture tile is this tall, and one line's worth of it repeats down the
// layer at that spacing. The width is the pattern's own period, so the tile
// holds a whole number of them and repeats across without a seam.
const TEXTURE_HEIGHT = 24;

/**
 * A tiling mask of one stroked path, for the texture that sits behind a tile's
 * flat color wash. The mask lets CSS paint the path with the active theme's
 * status color. The path is drawn in a `period` by `TEXTURE_HEIGHT` space, and
 * its corners come to a point.
 *
 * A path has to begin and end on the left and right edges of that space,
 * heading the same way at both, so the two ends butt together where the
 * pattern repeats. The round cap is what makes that joint clean: it fills the
 * stroke out to the edge, and the part that reaches past is clipped away.
 */
function strokeTexture(path: string, period: number): string {
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" ` +
    `width="${period}" height="${TEXTURE_HEIGHT}" ` +
    `viewBox="0 0 ${period} ${TEXTURE_HEIGHT}">` +
    `<path d="${path}" fill="none" stroke="black" ` +
    `stroke-width="${TEXTURE_WIDTH}" stroke-linecap="round"/></svg>`;
  const mask = `url("data:image/svg+xml,${encodeURIComponent(svg)}")`;
  return `--texture-mask:${mask};mask-size:${period}px ${TEXTURE_HEIGHT}px;` +
    `-webkit-mask-size:${period}px ${TEXTURE_HEIGHT}px;` +
    `mask-image:var(--texture-mask);-webkit-mask-image:var(--texture-mask)`;
}

// The wave rises and falls once across its period, which is long enough for a
// stroke this wide to follow without a crest reaching the trough below it. It
// starts and ends halfway up a rise, which is where the pattern repeats.
const WAVE_PERIOD = 60;
const WAVE_TEXTURE = strokeTexture(
  `M0 12q${WAVE_PERIOD / 4} -8 ${WAVE_PERIOD / 2} 0t${WAVE_PERIOD / 2} 0`,
  WAVE_PERIOD,
) + `;background-color:${statusLayer("warn", TEXTURE_ALPHA)}`;
// Two turns of the zig-zag, which puts its period at half the tile. It starts
// and ends halfway along a run rather than on a corner, which keeps every
// corner inside a tile, where the join between its two runs draws the point.
const ZIGZAG_TEXTURE = strokeTexture(
  "M0 12l6-6 12 12 12-12 12 12 6-6",
  48,
) + `;background-color:${statusLayer("bad", TEXTURE_ALPHA)}`;
// Two copies of the same dot grid make a triangular lattice, where each dot has
// six neighbors at one distance rather than a square lattice's four near ones
// and four far ones. The copies are one dot spacing apart across, one spacing
// times the square root of three apart down, and the second copy is shifted by
// half of each. That puts its dots above the midpoint of the gap between two
// dots of the first copy, one spacing away from both, and the same distance
// again from the two below.
const DOT_SPACING_PX = 16;
const DOT_ROW_PX = DOT_SPACING_PX * Math.sqrt(3);
const DOT_STIPPLE = `radial-gradient(${
  statusLayer("unknown", 0.15)
} 1px,transparent 1px)`;
const DOT_TEXTURE = [
  `background-image:${DOT_STIPPLE},${DOT_STIPPLE};`,
  `background-position:0 0,${DOT_SPACING_PX / 2}px ${
    (DOT_ROW_PX / 2).toFixed(2)
  }px;`,
  `background-size:${DOT_SPACING_PX}px ${DOT_ROW_PX.toFixed(2)}px`,
].join("");

// The tallest a tile is taken to be against its own width. The grid gives a
// tile at least 220 pixels across and lets its height follow its content, and
// the tightest the two come is a little under square, on the narrowest layout
// the grid produces. The margin above that carries a label or a sub line that
// wraps onto another line or two.
export const MAX_TILE_ASPECT = 1.5;

// The side of the square texture layer, as a percentage of the tile's width.
// Turning the layer sweeps its corners inward, so half its side has to reach
// the tile's corner from the tile's center — the tile's half-diagonal — at
// whatever angle the texture is turned to.
export const TEXTURE_LAYER_PCT = Math.ceil(Math.hypot(1, MAX_TILE_ASPECT) * 100);

/**
 * The texture a box of each class in `scopes` wears for its status, drawn in
 * the `.texture` layer it holds first, as its own first child or as the first
 * child of its link (linkedBox). The box needs a stacking context of its own
 * and to clip its overflow, as a tile has. The texture covers the whole of a
 * box up to MAX_TILE_ASPECT times as tall as it is wide, and the top of a
 * taller one, as tall as that.
 */
export function textureRules(scopes: readonly string[]): string {
  const each = (status: Status) =>
    scopes.map((scope) => `.${scope}.${status} .texture::before`).join(",");
  return `.texture{position:absolute;top:0;left:0;width:100%;aspect-ratio:1/${MAX_TILE_ASPECT};max-height:100%;z-index:-1;overflow:hidden;mask-image:linear-gradient(to bottom,#000 15%,transparent 70%)}
  .texture::before{content:"";position:absolute;top:50%;left:50%;width:${TEXTURE_LAYER_PCT}%;aspect-ratio:1;transform:translate(-50%,-50%) rotate(var(--turn,30deg))}
  ${each("unknown")}{${DOT_TEXTURE}}
  ${each("warn")}{${WAVE_TEXTURE};--turn:120deg}
  ${each("bad")}{${ZIGZAG_TEXTURE}}`;
}
