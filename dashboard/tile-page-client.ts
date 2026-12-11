/**
 * The browser half of the page of a tile shown on its own (tile-page.ts). The
 * page brings its tile up to date the way the dashboard does (tiles-client.ts),
 * so a reader's keyboard focus moves to the same link in a fresh rendering of
 * the tile, and it shows the times the tile marks in the reader's time zone.
 */

import { LIVE_PAGE_UPDATE } from "./live-page-client.ts";
import { reconcileTiles } from "./tiles-client.ts";
import { formatViewerTimes } from "./viewer-times.ts";

/** The id of the element that holds the tile on the page. */
export const TILE_PAGE_HOLDER = "tile-page";

/**
 * The page's own script. It shows the times on the page in the reader's time
 * zone, and those in each fresh rendering too. It then puts the rendering's
 * tile in place on the page, before the rendering is compared with the page,
 * so the comparison finds the tile unchanged.
 */
export const TILE_PAGE_SCRIPT = `
  const formatViewerTimes = ${formatViewerTimes.toString()};
  const reconcileTiles = ${reconcileTiles.toString()};
  const holder = (root) => root.querySelector(${
  JSON.stringify(`#${TILE_PAGE_HOLDER}`)
});
  formatViewerTimes();
  document.addEventListener(${JSON.stringify(LIVE_PAGE_UPDATE)}, (event) => {
    formatViewerTimes(
      event.detail.querySelectorAll('time[data-viewer-time][datetime]'),
    );
    reconcileTiles(
      holder(document),
      [...holder(event.detail).children].map((tile) => tile.cloneNode(true)),
    );
  });`;
