/**
 * Shows a tile that has a page of its own (`Tile.page`) on that page, in place
 * of the dashboard. The page is live, so it follows the tile's collections as
 * the dashboard would, and its favicon shows the tile's status.
 */

import { livePageResponse } from "./live-page.ts";
import { renderTile, TILE_STYLES } from "./render.ts";
import { TILE_PAGE_HOLDER, TILE_PAGE_SCRIPT } from "./tile-page-client.ts";
import { escapeHtml } from "./tile-render-values.ts";
import type { Route, TilePage, TileView } from "./types.ts";

/** The route of `page`, which shows the tile labeled `label` as `view` gives it. */
export function tilePageRoute(
  label: string,
  page: TilePage,
  view: () => TileView,
): Route {
  return {
    path: page.path,
    live: true,
    handler: () => {
      const shown = view();
      return livePageResponse({
        title: escapeHtml(page.title),
        styles: `${TILE_STYLES}
  body{max-width:none}
  .note .key{display:inline-flex;align-items:center;gap:5px;margin-right:14px}`,
        body: `<div id="${TILE_PAGE_HOLDER}">${renderTile(label, shown)}</div>${
          page.note === undefined ? "" : `<p class="note">${page.note}</p>`
        }`,
        script: TILE_PAGE_SCRIPT,
        status: shown.status,
      });
    },
  };
}
