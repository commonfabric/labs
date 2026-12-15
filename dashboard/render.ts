/**
 * Renders every tile the same way, turning each one's `TileView` into the same
 * markup whatever produced it. The shell around them wraps the grid in the
 * page, together with the links to the other pages and the client that
 * listens for updates.
 */

import type { Status, TilePage } from "./types.ts";
export { renderTile } from "./tile-render.ts";
import { escapeHtml } from "./tile-render-values.ts";
import { REPOS_PATH } from "./repo-page-href.ts";
import {
  type Arrangements,
  type Labeled,
  arrangementRules,
  fitBoard,
  MIN_BOARD_SCALE,
} from "./board-fit.ts";
import {
  BOTTOM_CHART_RULES,
  DASHBOARD_GRID_RULE,
  TILE_BOX_RULE,
  tileContentRules,
} from "./chart-layout.ts";
import { SPARKLINE_HEIGHT } from "./lib.ts";
import { STATUS_EDGE, STATUS_WASH } from "./palette.ts";
import { faviconHref, faviconLink, type FaviconStatus } from "./favicon.ts";
import { GREEN_STAR_RULES } from "./green-star.ts";
import { paintStatusFavicon } from "./favicon-client.ts";
import { RUNNERS_PATH } from "./runners-paths.ts";
import { followUpdates, liveUpdateStream } from "./stream-client.ts";
import { paintDashboardMessageInput } from "./dashboard-message-client.ts";
import { reconcileTiles } from "./tiles-client.ts";
import { receivedText } from "./sent-text.ts";
import {
  MAX_TILE_ASPECT,
  TEXTURE_LAYER_PCT,
  textureRules,
} from "./texture.ts";
import { formatViewerTimes } from "./viewer-times.ts";
import { DASHBOARD_HEADER_RULES, dashboardHeader } from "./dashboard-header.ts";
import {
  DASHBOARD_MESSAGE_FADE_MS,
  DASHBOARD_MESSAGE_MAX_LENGTH,
  DASHBOARD_MESSAGE_VISIBLE_MS,
  dashboardMessageOpacity,
  type DashboardMessage,
} from "./dashboard-message.ts";
import {
  DASHBOARD_THEME_CLIENT,
  DASHBOARD_THEME_HEAD,
  DASHBOARD_THEME_STYLES,
  dashboardThemeToggle,
  statusLayer,
} from "./theme.ts";

const FAVICON_PNG_HREFS = JSON.stringify({
  good: faviconHref("good"),
  warn: faviconHref("warn"),
  bad: faviconHref("bad"),
  "bad-crying": faviconHref("bad-crying"),
});
const PAINT_STATUS_FAVICON = paintStatusFavicon.toString();
const LIVE_UPDATE_STREAM = liveUpdateStream.toString();
const FOLLOW_UPDATES = followUpdates.toString();
const DASHBOARD_MESSAGE_OPACITY = dashboardMessageOpacity.toString();
const PAINT_DASHBOARD_MESSAGE_INPUT = paintDashboardMessageInput.toString();
const RECONCILE_TILES = reconcileTiles.toString();
const RECEIVED_TEXT = receivedText.toString();
const FIT_BOARD = fitBoard.toString();

// How long past the refresh interval the freshness indicator stays orange before
// it turns red. The page treats the same span of silence from the server as a
// stream that has stopped delivering, and reconnects.
const STALE_GRACE_MS = 10_000;

export const FAVICON_CRY_AFTER_MS = 60 * 60 * 1000;

const STATUSES: readonly Status[] = ["good", "warn", "bad", "unknown"];

// A tile's own color: the wash behind it and the border around it, both
// stronger the more serious the status is. An unknown tile takes neither and
// keeps the neutral border below.
const TILE_RULES = STATUSES.filter((s) => s !== "unknown").map((s) =>
  `  .tile.${s}{border-color:${
    statusLayer(s, STATUS_EDGE[s])
  };background:${statusLayer(s, STATUS_WASH[s])}}`
).join("\n");

const BIG_RULES = STATUSES.map((s) =>
  `.big.${s}{color:var(--status-${s}-text)}`
)
  .join("");

/**
 * The styles of a tile, wherever it is shown: its box, its color and texture,
 * and its contents.
 */
export const TILE_STYLES = `${TILE_BOX_RULE}
  ${BOTTOM_CHART_RULES}
${TILE_RULES}
  .tile.unknown{border-color:var(--border-strong)}
  /* Each status carries a texture as well as a color, so the dashboard reads at a
     glance and without relying on color alone: dots for gray, waves for
     amber, zig-zags for red. The waves run across the zig-zags, a quarter turn
     from the angle the others take. The texture layer covers the tile, up to
     ${MAX_TILE_ASPECT} times as tall as it is wide, and the top of a taller
     tile, as tall as that. It sits above the color wash and below the
     content. It carries the fade: whole for its top seventh, thinning from
     there, and gone seven tenths of the way down. Inside it the texture is
     turned on an angle, on a square layer centered on it and measured from
     the tile's width. Turning a box sweeps its corners inward, so the layer
     only still covers the box if half its side reaches the box's corner from
     the center. That distance is the box's half-diagonal, which
     ${TEXTURE_LAYER_PCT}% of the width clears for a box up to
     ${MAX_TILE_ASPECT} times as tall as it is wide. The fade is measured
     against the box and the texture is drawn in the turned frame, which is
     why they are two boxes rather than one. */
  ${textureRules(["tile"])}
  ${tileContentRules(SPARKLINE_HEIGHT)}
  ${BIG_RULES}
  ${GREEN_STAR_RULES}
  a.cell{display:block}
  a.cell:hover{outline:1px solid var(--accent);outline-offset:-1px}
  a.tile.link:hover,.tile.link:has(>.tile-head:hover){border-color:var(--border-hover)}
  .ev{display:flex;align-items:center;gap:11px;padding:6px 0;font-size:13px}.ev+.ev{border-top:1px solid var(--divider)}
  .ev .t{color:var(--text-muted);min-width:54px;flex:none}
  .evtxt{flex:1;min-width:0;overflow:clip;overflow-clip-margin:3px;text-overflow:ellipsis;white-space:nowrap}
  .evtxt a{color:inherit;text-decoration:none;transition:color .1s}.evtxt:has(:focus-visible){white-space:normal}.evtxt a:hover{color:var(--text-strong)}.evtxt a.pr{color:var(--accent)}.evtxt a.pr:hover{text-decoration:underline}
  .evdur{color:var(--text-muted);text-decoration:none;text-align:right;min-width:64px;flex:none;font-variant-numeric:tabular-nums}
  a.evdur:hover{color:var(--accent)}
  .evarrow{color:var(--icon-subtle);text-decoration:none;flex:none;font-size:11px;transition:color .1s}
  .evarrow:hover{color:var(--text-subtle)}`;

/** The link at the foot of the dashboard that opens `page`. */
const pageLink = (page: TilePage): string =>
  `<a class="pill" href="${escapeHtml(page.path)}">${escapeHtml(page.icon)} ${
    escapeHtml(page.title)
  }</a>`;

export function shell(
  gridHtml: string,
  ago: number,
  refreshMs: number,
  shellVersion: string,
  status: FaviconStatus,
  arrangements: Arrangements<Labeled>,
  serverRedSince: number | null = null,
  serverRedAgeMs: number | null = null,
  message: DashboardMessage = { text: "", updatedAt: null, revision: 0 },
  pages: readonly TilePage[] = [],
): string {
  return `<!doctype html><html><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><title>Dashboard — LIVE</title>
${DASHBOARD_THEME_HEAD}
${faviconLink(status)}
<style>
${DASHBOARD_THEME_STYLES}
  body{margin:0;background:var(--page);color:var(--text);font-family:-apple-system,Segoe UI,Roboto,sans-serif;padding:18px 20px 26px;margin:0 auto}
  ${DASHBOARD_HEADER_RULES}
  ${DASHBOARD_GRID_RULE}
  ${arrangementRules(arrangements)}
  ${TILE_STYLES}
  .note{font-size:11px;color:var(--text-faint);margin-top:14px}
  code{background:var(--surface-code);padding:1px 5px;border-radius:4px}
  /* The ways to the repository pages, the runners page, and the pages of
     tiles shown on their own sit at the foot of the page, across from the
     theme switch. */
  .foot{display:flex;flex-wrap:wrap;align-items:flex-end;gap:12px}
</style></head><body>
  ${dashboardHeader(message.text, DASHBOARD_MESSAGE_MAX_LENGTH, ago)}
  <div class="grid" id="dashboard-grid" data-arrangement="0">${gridHtml}</div>
  <div class="foot"><a class="pill" href="${REPOS_PATH}">▤ Repositories</a><a class="pill" href="${RUNNERS_PATH}">● Runners</a>${
    pages.map(pageLink).join("")
  }${dashboardThemeToggle()}</div>
${DASHBOARD_THEME_CLIENT}
<script>
  const REFRESH = ${refreshMs};
  const RED_AFTER = REFRESH + ${STALE_GRACE_MS};
  const SHELL_VERSION = ${JSON.stringify(shellVersion)};
  const COL = ${
    JSON.stringify({
      green: "var(--status-good-text)",
      amber: "var(--status-warn-text)",
      red: "var(--status-bad-text)",
    })
  };
  const EDGE = ${
    JSON.stringify({
      green: "var(--status-good)",
      amber: "var(--status-warn)",
      red: "var(--status-bad)",
    })
  };
  const FAVICONS = ${FAVICON_PNG_HREFS};
  const FAVICON_CRY_AFTER_MS = ${FAVICON_CRY_AFTER_MS};
  const paintStatusFavicon = ${PAINT_STATUS_FAVICON};
  const dashboardMessageOpacity = ${DASHBOARD_MESSAGE_OPACITY};
  const paintDashboardMessageInput = ${PAINT_DASHBOARD_MESSAGE_INPUT};
  const reconcileTiles = ${RECONCILE_TILES};
  const receivedText = ${RECEIVED_TEXT};
  const liveUpdateStream = ${LIVE_UPDATE_STREAM};
  const followUpdates = ${FOLLOW_UPDATES};
  const badge = document.getElementById('livebadge');
  const badgeText = document.getElementById('livetext');
  const dot = document.getElementById('freshdot');
  const agotext = document.getElementById('agotext');
  const messageForm = document.getElementById('dashboard-message-form');
  const messageInput = document.getElementById('dashboard-message');
  const messageStatus = document.getElementById('dashboard-message-status');
  ${formatViewerTimes.toString()}
  formatViewerTimes();
  const grid = document.getElementById('dashboard-grid');
  const fitBoard = ${FIT_BOARD};
  const fit = () => fitBoard(document.body, grid, ${arrangements.length}, ${MIN_BOARD_SCALE});
  fit();
  addEventListener('resize', fit);
  let base = ${ago};
  let t0 = Date.now();
  let faviconServerRedSince = ${serverRedSince};
  let faviconServerRedAgeMs = ${serverRedAgeMs};
  let faviconStartedAt = performance.now();
  let savedMessageText = messageInput.value;
  let messageUpdatedAt = ${message.updatedAt};
  let messageRevision = ${message.revision};
  let messageDirty = false;
  let messageSaveSequence = 0;
  let messageSavePending = false;
  function paintDashboardMessage(now) {
    const state = {
      savedText: savedMessageText,
      updatedAt: messageUpdatedAt,
      draftProtected: messageDirty || messageSavePending,
    };
    paintDashboardMessageInput(
      messageInput,
      state,
      now,
      ${DASHBOARD_MESSAGE_VISIBLE_MS},
      ${DASHBOARD_MESSAGE_FADE_MS},
    );
    savedMessageText = state.savedText;
    messageUpdatedAt = state.updatedAt;
  }
  function applyDashboardMessage(next) {
    if (next.revision < messageRevision) return;
    savedMessageText = next.text;
    messageUpdatedAt = next.updatedAt;
    messageRevision = next.revision;
    if (!messageDirty && !messageSavePending) messageInput.value = next.text;
    paintDashboardMessage(Date.now());
  }
  async function saveDashboardMessage() {
    const saveSequence = ++messageSaveSequence;
    const text = messageInput.value;
    messageDirty = false;
    messageSavePending = true;
    messageStatus.textContent = 'Saving…';
    messageInput.style.opacity = '1';
    try {
      const response = await fetch('/message', {
        method: 'PUT',
        headers: { 'content-type': 'application/json' },
        body: JSON.stringify({ text }),
      });
      if (!response.ok) throw new Error('Message save failed');
      const saved = await response.json();
      applyDashboardMessage(saved);
      if (saveSequence !== messageSaveSequence) return;
      messageSavePending = false;
      if (!messageDirty) messageInput.value = savedMessageText;
      messageInput.removeAttribute('aria-invalid');
      messageStatus.textContent = '';
    } catch {
      if (saveSequence !== messageSaveSequence) return;
      messageSavePending = false;
      messageDirty = true;
      messageInput.setAttribute('aria-invalid', 'true');
      messageStatus.textContent = 'Message could not be saved.';
    }
  }
  messageForm.addEventListener('submit', (event) => {
    event.preventDefault();
    messageInput.blur();
  });
  messageInput.addEventListener('input', () => {
    messageDirty = true;
    messageInput.style.opacity = '1';
    messageInput.removeAttribute('aria-invalid');
    messageStatus.textContent = '';
  });
  messageInput.addEventListener('blur', () => {
    if (messageDirty) void saveDashboardMessage();
  });
  function paint() {
    const now = Date.now();
    const ago = base + Math.floor((now - t0) / 1000);
    agotext.textContent = 'updated ' + ago + 's ago';
    // Fresh up to the refresh interval, then orange for 10s, then red.
    const state = ago * 1000 <= REFRESH ? 'green' : ago * 1000 <= RED_AFTER ? 'amber' : 'red';
    dot.className = 'dot ' + state;
    agotext.style.color = COL[state];
    // The badge says which of the two the stale data means: the server is there
    // and has nothing new, or the page cannot hear it.
    badgeText.textContent = updates.check(now) ? '● LIVE' : '● OFFLINE';
    // LIVE badge: green only when fresh AND no tile is gray; gray if a tile is gray;
    // when stale, the border takes the orange/red and the contents go gray.
    const anyGray = document.querySelector('.tile.unknown') !== null;
    if (state !== 'green') { badge.style.borderColor = EDGE[state]; badge.style.color = 'var(--status-unknown-text)'; }
    else if (anyGray) { badge.style.borderColor = 'var(--status-unknown)'; badge.style.color = 'var(--status-unknown-text)'; }
    else { badge.style.borderColor = 'var(--status-good-text)'; badge.style.color = 'var(--status-good-text)'; }
    paintStatusFavicon(
      FAVICONS,
      FAVICON_CRY_AFTER_MS,
      faviconServerRedSince,
      faviconServerRedAgeMs,
      faviconStartedAt,
    );
    paintDashboardMessage(now);
  }
  // The markup of the tiles as the stream last sent it, which each update's
  // edits apply to.
  let markup = '';
  const updates = followUpdates(() => new EventSource('/events'), RED_AFTER, paint, {
    update: (data) => {
      const update = JSON.parse(data);
      if (update.shellVersion !== SHELL_VERSION) { location.reload(); return; }
      markup = receivedText(markup, update.gridHtml);
      const template = document.createElement('template');
      template.innerHTML = markup;
      formatViewerTimes(template.content.querySelectorAll('time[data-viewer-time][datetime]'));
      reconcileTiles(grid, Array.from(template.content.children));
      fit();
      base = update.ageSeconds;
      t0 = Date.now();
      faviconServerRedSince = update.faviconRedSince;
      faviconServerRedAgeMs = update.faviconRedAgeMs;
      faviconStartedAt = performance.now();
      applyDashboardMessage(update.message);
    },
  });
  paint();
  setInterval(paint, 1000);
  // A background tab's timers are throttled to about one a minute, and a
  // sleeping machine's stop altogether. These two events fire as the page comes
  // back into use, which is when someone is there to read it.
  document.addEventListener('visibilitychange', paint);
  addEventListener('online', paint);
</script></body></html>`;
}
