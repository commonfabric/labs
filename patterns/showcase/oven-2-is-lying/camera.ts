/**
 * Moves a tall picture behind a narrow opening.
 *
 * `along` is 0 when the picture's left (or top) edge touches the opening's
 * edge, and 1 when the opposite edges touch. A point that far along the picture
 * then sits that far along the opening. CSS can place the picture from `along`
 * alone, so a view that cannot measure anything still knows what is visible.
 */

/** The share of the picture's width that a phone shows at zoom 1. */
const PHONE_SPAN = 0.44;

/** Keeps a fraction between 0 and 1. */
export function clamp(value: number): number {
  return Math.min(1, Math.max(0, value));
}

/** Drops the digits that nobody can see. A style cannot hold a number that is
 * written with an exponent, such as 2e-17. */
export function rounded(value: number): number {
  return Math.round(value * 100_000) / 100_000;
}

/** Returns the `along` that brings a point near the middle of the opening. */
function centered(point: number, span: number): number {
  return span >= 1 ? 0.5 : clamp((point - span / 2) / (1 - span));
}

/** Looks at a point across the room, on a phone or a wider screen. */
export function lookAcross(x: number, zoom: number): number {
  return centered(x, PHONE_SPAN / Math.max(1, zoom));
}

/** Looks at a point up or down the wall. */
export function lookUp(y: number, zoom: number): number {
  return centered(y, 1 / Math.max(1, zoom));
}

/**
 * Returns the next closer (`by` 1) or wider (`by` -1) zoom. Zoom 0 shows the
 * whole room. The others multiply the height of the opening.
 */
export function zoomed(zoom: number, by: number): number {
  if (by < 0) return zoom > 2 ? 1.7 : zoom > 1 ? 1 : 0;
  return zoom < 1 ? 1 : zoom < 1.7 ? 1.7 : 2.8;
}

/**
 * Returns the point across the room that is near the middle of the opening. In
 * the view of the whole room, it is the point that one step closer shows.
 */
export function centerOf(along: number, zoom: number): number {
  const span = PHONE_SPAN / Math.max(1, zoom);
  return along * (1 - span) + span / 2;
}
