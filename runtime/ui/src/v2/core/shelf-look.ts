// The look of what is private to its viewer, shared by `cf-shelf` and by the
// Shelf mark every component draws: one accent, a tint and an edge made from
// it, and one lock. The tint and the edge are the accent mixed into
// transparency, so that they sit on a light surface and on a dark one alike.

import { css, unsafeCSS } from "lit";

/** The color the look is made from: the theme's primary. */
export const shelfAccent = css`var(
  --cf-shelf-accent,
  var(--cf-theme-color-primary, #4979fa)
)`;

/** The fill of a private surface. */
export const shelfTint = css`var(
  --cf-shelf-surface,
  color-mix(in srgb, ${shelfAccent} 7%, transparent)
)`;

/** The line around a private surface. */
export const shelfEdge = css`var(
  --cf-shelf-border,
  color-mix(in srgb, ${shelfAccent} 32%, transparent)
)`;

/** The color of the lock and of the words that go with it. */
export const shelfInk = css`var(
  --cf-shelf-ink,
  color-mix(in srgb, ${shelfAccent} 62%, var(--cf-theme-color-text, #34373c))
)`;

/** The lock's body, in a 16 by 16 box. */
export const SHELF_LOCK_BODY = { x: 3, y: 7, width: 10, height: 7, rx: 1.75 };

/** The lock's shackle, in the same box, drawn as a stroke. */
export const SHELF_LOCK_SHACKLE = "M5.5 7.5V5a2.5 2.5 0 0 1 5 0v2.5";

/** The width of the shackle's stroke. */
export const SHELF_LOCK_STROKE = 1.5;

const { x, y, width, height, rx } = SHELF_LOCK_BODY;

/** The lock as an image, for a mask that takes its color from the element. */
export const shelfLockImage = unsafeCSS(
  `url("data:image/svg+xml,` + encodeURIComponent(
    `<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 16 16'>` +
      `<rect x='${x}' y='${y}' width='${width}' height='${height}' ` +
      `rx='${rx}'/><path d='${SHELF_LOCK_SHACKLE}' fill='none' ` +
      `stroke='#000' stroke-width='${SHELF_LOCK_STROKE}'/></svg>`,
  ) + `")`,
);
