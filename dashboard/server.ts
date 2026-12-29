#!/usr/bin/env -S deno run --allow-net --allow-run=deno,git --allow-read --allow-write --allow-env

/**
 * Runs the dashboard: the live page everything else in this package feeds.
 * Each tile lives under tiles/ and is registered once in registry.ts, and
 * this file stays generic about all of them. It schedules every tile's
 * collect() on that tile's own interval, renders the results uniformly, serves
 * the page, pushes updates down the event stream, and mounts whatever
 * drill-down routes a tile declares. It knows nothing about individual tiles.
 *
 *   cd <repo root>
 *   deno run --allow-net --allow-run=deno,git --allow-read --allow-write \
 *     --allow-env dashboard/server.ts
 *   open http://localhost:8731
 *
 * The token-gated tiles read optional environment variables, and each one
 * grays out cleanly when its own is unset:
 *   SIGNOZ_URL, SIGNOZ_API_KEY        production error-rate tile
 *   GCP_BILLING_TABLE                 cloud-spend tile, over the BigQuery REST
 *                                     API, authenticating as the workload in
 *                                     GKE or with GCP_SA_KEY locally
 *   ROUTER_USAGE_TABLES               router usage tile, over the same API with
 *                                     the same credentials
 *   DISCORD_BOT_TOKEN, DISCORD_GUILD_ID   online-by-role tile
 *   GH_TOKEN                          GitHub tiles; read access to the
 *                                     organization's members also powers the
 *                                     organization-users tile
 *   GH_BILLING_TOKEN                  optional dedicated token for GitHub
 *                                     organization or enterprise billing
 *   GH_APP_CLIENT_ID, GH_APP_PRIVATE_KEY   a GitHub App the GitHub tiles
 *                                     authenticate as in place of GH_TOKEN
 */

import { minOf } from "@commonfabric/collections/math";
import type { GitHubDelivery } from "@commonfabric/github-webhooks/relay";
import { describeFailure } from "@commonfabric/js-values/describe-failure";
import { isObjectNotArray } from "@commonfabric/js-values/types";
import { CI_WORKFLOW, PORT, REPO, TICK_MS } from "./config.ts";
import { ARRANGEMENTS, latestCiJobs, TILES } from "./registry.ts";
import { tileCopies } from "./board-fit.ts";
import { changesRunSource, makeCtx } from "./ctx.ts";
import { RunLists } from "./github-runs.ts";
import { type GitHubWebhooks, githubWebhooks } from "./github-webhooks.ts";
import { greenBranchOf } from "./green-branch.ts";
import { dashboardCacheFile } from "./history-files.ts";
import {
  escapeHtml,
  friendlyError,
  githubOperationsInProgress,
} from "./lib.ts";
import { faviconPng, faviconStatus } from "./favicon.ts";
import type { FaviconStatus } from "./favicon.ts";
import { renderTile, shell } from "./render.ts";
import { type SentText, textToSend } from "./sent-text.ts";
import {
  type Ctx,
  type Run,
  runSource,
  type RunSource,
  runSourceKey,
  type Tile,
  type TileView,
} from "./types.ts";
import { livePages } from "./live-page.ts";
import { tilePageRoute } from "./tile-page.ts";
import { dashboardRunnerController, type RunnerController } from "./runner-controller.ts";
import { dashboardRunnersGitHub, RunnersFeed } from "./runners-feed.ts";
import { runnersPage } from "./runners-page.ts";
import {
  RUNNERS_CHANGED_PATH,
  RUNNERS_KEY_PATH,
  RUNNERS_PATH,
  RUNNERS_SOCKET_PATH,
} from "./runners-paths.ts";
import { type Board, repoPagesRoute } from "./repo-page.ts";
import { SERVING_VERSION, withVersionHeader } from "./version.ts";
import {
  DASHBOARD_MESSAGE_MAX_LENGTH,
  type DashboardMessage,
  DashboardMessageStore,
} from "./dashboard-message.ts";

// The tiles the dashboard shows, and the pages of those it leaves to pages of
// their own, with their labels.
const DASHBOARD_TILES = TILES.filter((tile) => !tile.page);
// How many times the page shows each of them at once.
const TILE_COPIES = tileCopies(ARRANGEMENTS);
const TILE_PAGES = TILES.flatMap((tile) => tile.page ? [tile.page] : []);
const PAGE_TILE_LABELS = new Set(
  TILES.flatMap((tile) => tile.page ? [tile.label] : []),
);

const ctx = makeCtx(
  greenBranchOf,
  new RunLists(dashboardCacheFile("fabric-wall-run-lists-tiles.json")),
);
// The runners page's feed, which `start()` binds to the relay it follows.
const RUNNERS_FILES = {
  recent: dashboardCacheFile("fabric-wall-runners-recent.json"),
  labels: dashboardCacheFile("fabric-wall-runners-labels.json"),
};
const runnerController = dashboardRunnerController();
let runnersFeed = new RunnersFeed(
  dashboardRunnersGitHub(),
  githubWebhooks,
  SERVING_VERSION,
  RUNNERS_FILES,
  runnerController,
);
const views = new Map<string, TileView>();
const lastRun = new Map<string, number>();
const activityBadges = new Map<string, string>();
const lastActivityRun = new Map<string, number>();
const activeActivityUpdates = new Set<string>();
const runSnapshots = new Map<string, Run[]>();
const runSourceErrors = new Map<string, string>();
const lastSourceTileRun = new Map<string, number>();
// The sources a relay delivery has changed since their fetch last started.
const changedSources = new Set<string>();
interface ActiveTileUpdate {
  count: number;
  startedAt: number;
  stale: boolean;
}
const activeTileUpdates = new Map<string, ActiveTileUpdate>();
const activeRunSourceUpdates = new Set<string>();
let lastChange = 0;
let faviconRedSince: number | null = null;
const dashboardMessageStore = new DashboardMessageStore();
let dashboardMessage: DashboardMessage = {
  text: "",
  updatedAt: null,
  revision: 0,
};

export function nextFaviconRedSince(
  current: number | null,
  status: FaviconStatus,
  now: number,
): number | null {
  return status === "bad" ? current ?? now : null;
}

function updateFaviconRedSince(now: number, recoveryIsSettled = true): void {
  const status = faviconStatus(
    DASHBOARD_TILES.flatMap((tile) => {
      const view = views.get(tile.label);
      return view ? [activeTileView(tile, view).status] : [];
    }),
  );
  if (status === "bad" || recoveryIsSettled) {
    faviconRedSince = nextFaviconRedSince(faviconRedSince, status, now);
  }
}

interface DashboardUpdate {
  gridHtml: string;
  ageSeconds: number;
  shellVersion: string;
  faviconStatus: FaviconStatus;
  faviconRedSince: number | null;
  faviconRedAgeMs: number | null;
  message: DashboardMessage;
}

function dashboardUpdate(currentViews: ReadonlyMap<string, TileView> = views): DashboardUpdate {
  const grid: string[] = [];
  const statuses: TileView["status"][] = [];
  for (const t of DASHBOARD_TILES) {
    const v = activeTileView(t, currentViews.get(t.label) ?? { status: "unknown" });
    statuses.push(v.status);
    for (let copy = 0; copy < (TILE_COPIES.get(t.label) ?? 1); copy++) {
      grid.push(renderTile(t.label, v, copy));
    }
  }
  const now = Date.now();
  const ageSeconds = lastChange
    ? Math.max(0, Math.floor((now - lastChange) / 1000))
    : 0;
  return {
    gridHtml: grid.join(""),
    ageSeconds,
    shellVersion: SERVING_VERSION,
    faviconStatus: faviconStatus(statuses),
    faviconRedSince,
    faviconRedAgeMs: faviconRedSince === null
      ? null
      : Math.max(0, now - faviconRedSince),
    message: { ...dashboardMessage },
  };
}

async function refreshDashboardMessage(): Promise<boolean> {
  try {
    const refreshed = await dashboardMessageStore.refresh();
    const previous = dashboardMessage;
    dashboardMessage = refreshed.message;
    return refreshed.expired ||
      previous.text !== dashboardMessage.text ||
      previous.updatedAt !== dashboardMessage.updatedAt ||
      previous.revision !== dashboardMessage.revision;
  } catch (error) {
    console.error(describeFailure(error));
    return false;
  }
}

/**
 * A `DashboardUpdate` as the event stream carries it: its markup as the edits
 * from the markup the same stream carried before.
 */
export interface DashboardEvent extends Omit<DashboardUpdate, "gridHtml"> {
  gridHtml: SentText;
}

type Client = ReadableStreamDefaultController<Uint8Array>;
export const clients = new Set<Client>();
// The update each client was last sent, which its next one is sent as edits
// to. A client that has been sent none is sent the whole markup.
const sentTo = new WeakMap<Client, DashboardUpdate>();
const enc = new TextEncoder();
const encodeUpdate = (before: DashboardUpdate | undefined, update: DashboardUpdate) => {
  const event: DashboardEvent = {
    ...update,
    gridHtml: textToSend(before?.gridHtml, update.gridHtml),
  };
  return enc.encode(`event: update\ndata: ${JSON.stringify(event)}\n\n`);
};
// Sends `event(c)` to each client `c`, dropping a dead controller so the set
// cannot grow forever.
const send = (event: (c: Client) => Uint8Array) => {
  for (const c of clients) {
    try {
      c.enqueue(event(c));
    } catch {
      clients.delete(c);
    }
  }
};
export const broadcast = (update: DashboardUpdate) => {
  // Clients sent the same update before share one encoding of this one.
  const events = new Map<DashboardUpdate | undefined, Uint8Array>();
  send((c) => {
    const before = sentTo.get(c);
    const event = events.get(before) ?? encodeUpdate(before, update);
    events.set(before, event);
    sentTo.set(c, update);
    return event;
  });
};
// A tick that collects nothing publishes nothing, so a browser cannot read
// silence as a fault unless the server speaks on its own schedule. The
// heartbeat is that schedule: a browser that stops hearing it replaces its
// stream. The SSE data field carries the tick count because an event with no
// data is not delivered to the page.
let beats = 0;
export const heartbeat = () => {
  const ping = enc.encode(`event: ping\ndata: ${++beats}\n\n`);
  send(() => ping);
};

const runSourceTileKey = (source: RunSource, tile: Tile): string => `${runSourceKey(source)} ${tile.label}`;

function beginTileUpdate(tile: Tile, startedAt: number): void {
  const active = activeTileUpdates.get(tile.label);
  if (active) {
    active.count++;
  } else {
    activeTileUpdates.set(tile.label, {
      count: 1,
      startedAt,
      stale: false,
    });
  }
}

function finishTileUpdate(tile: Tile): void {
  const active = activeTileUpdates.get(tile.label);
  if (!active || active.count === 1) activeTileUpdates.delete(tile.label);
  else active.count--;
}

// How many collections of each tile have started, and the number of the
// latest one whose view was published. A collection's view is published only
// while no collection of the same tile that started after it has been, so a
// slow collection never replaces what a later one showed.
const collectionsStarted = new Map<string, number>();
const collectionsPublished = new Map<string, number>();

function startCollection(tile: Tile): number {
  const collection = (collectionsStarted.get(tile.label) ?? 0) + 1;
  collectionsStarted.set(tile.label, collection);
  return collection;
}

function claimPublication(tile: Tile, collection: number): boolean {
  if (collection < (collectionsPublished.get(tile.label) ?? 0)) return false;
  collectionsPublished.set(tile.label, collection);
  return true;
}

// The snapshots a source's collection read, numbered in the order they were
// taken, and the context the tiles collected from them read them through.
interface SnapshotsTaken {
  taken: number;
  base: Ctx;
  snapshots: ReadonlyMap<string, Run[]>;
  errors: ReadonlyMap<string, string>;
}
let snapshotsTaken = 0;

// The newest snapshots each tile that reads run sources was published beside
// its neighbours from, by label.
const publishedFrom = new Map<string, SnapshotsTaken>();

function rememberPublishedFrom(tile: Tile, from: SnapshotsTaken): void {
  const held = publishedFrom.get(tile.label);
  if (!held || held.taken < from.taken) publishedFrom.set(tile.label, from);
}

// Tiles to collect again once they are no longer being collected, by label:
// ones that asked to be while a collection of theirs was under way, and ones
// left out of a source's collection because they were busy.
const collectAgainWhenIdle = new Map<string, () => Promise<void>>();

// Collects a tile again, ahead of its interval. One that reads run sources is
// collected from the snapshots it was last published from, without fetching
// them again, so its view describes the same runs as its neighbours. A tile
// being collected already is collected again once that collection's view is
// out.
function collectAgain(tile: Tile, collect = () => collectFromPublished(tile)): void {
  if (activeTileUpdates.has(tile.label)) {
    collectAgainWhenIdle.set(tile.label, collect);
    return;
  }
  collect().catch((error) =>
    console.error(`tile "${tile.label}" could not be collected again:`, error)
  );
}

// Starts the collections asked for of those of `tiles` no longer being
// collected. Called once a collection's views are published.
function collectAgainIfIdle(tiles: readonly Tile[]): void {
  for (const tile of tiles) {
    const collect = collectAgainWhenIdle.get(tile.label);
    if (collect && !activeTileUpdates.has(tile.label)) {
      collectAgainWhenIdle.delete(tile.label);
      collectAgain(tile, collect);
    }
  }
}

// Collects a tile that reads no run sources with `base` and publishes its view.
async function refreshTile(tile: Tile, base: Ctx): Promise<void> {
  // A tile the board holds no collection of is left for the next tick.
  const again = async () => {
    if (lastRun.has(tile.label)) await refreshTile(tile, base);
  };
  beginTileUpdate(tile, Date.now());
  let view: TileView;
  try {
    view = await collectView(
      tile,
      { ...base, collectAgain: () => collectAgain(tile, again) },
      (intermediate) => publishIntermediateView(tile, intermediate),
    );
  } finally {
    finishTileUpdate(tile);
  }
  publishViews([{ tile, view }], allUpdatesSettled());
  collectAgainIfIdle([tile]);
}

async function collectFromPublished(tile: Tile): Promise<void> {
  const from = publishedFrom.get(tile.label);
  if (!from) return;
  const collection = startCollection(tile);
  beginTileUpdate(tile, Date.now());
  let view: TileView;
  try {
    view = withSourceHealth(
      tile,
      await collectView(
        tile,
        snapshotCtx(from.base, from.snapshots, from.errors, tile),
      ),
      from.snapshots,
      from.errors,
    );
  } finally {
    finishTileUpdate(tile);
  }
  if (claimPublication(tile, collection)) {
    publishViews([{ tile, view }], allUpdatesSettled());
  }
  collectAgainIfIdle([tile]);
}

function allUpdatesSettled(): boolean {
  return activeTileUpdates.size === 0 && activeRunSourceUpdates.size === 0;
}

const STALE_UPDATE_MS = 60_000;
const STALE_UPDATE_SUB = "refresh still pending";

function activeTileView(tile: Tile, view: TileView): TileView {
  const badge = activityBadges.get(tile.label);
  if (badge) view = { ...view, aside: badge + (view.aside ?? "") };
  if (!activeTileUpdates.get(tile.label)?.stale) return view;
  return tile.showOnlyCompletedViews
    ? { ...view, sub: STALE_UPDATE_SUB }
    : { ...view, status: "unknown", sub: STALE_UPDATE_SUB };
}

function grayStaleTileUpdates(now: number): void {
  const newlyStale: string[] = [];
  const descriptions: string[] = [];
  for (const [label, active] of activeTileUpdates) {
    if (active.stale || now - active.startedAt < STALE_UPDATE_MS) continue;
    active.stale = true;
    newlyStale.push(label);
    descriptions.push(`"${label}" (${Math.max(0, now - active.startedAt)} ms)`);
  }
  if (newlyStale.length) {
    const sources = [...activeRunSourceUpdates];
    const github = githubOperationsInProgress(now).map((operation) =>
      `${operation.id} ${operation.path} (${operation.stage}, ${operation.elapsedMs} ms)`
    );
    console.error(
      `dashboard refresh still pending: tiles ${descriptions.join(", ")}; ` +
        `active run sources ${sources.length ? sources.join(", ") : "none"}; ` +
        `active GitHub operations ${github.length ? github.join(", ") : "none"}`,
    );
    showChanges(newlyStale, now, false);
  }
}

interface RunSourceGroup {
  source: RunSource;
  tiles: Tile[];
}

// A source due for a fetch: the tiles to collect from it, and the tiles due
// that are still being collected. Those count as collected with it, so they
// stay on its schedule rather than falling due on their own and fetching the
// source for themselves, and they are collected from its snapshots once their
// collection under way is published.
interface DueSource extends RunSourceGroup {
  busy: Tile[];
}

function groupRunSources(tiles: Tile[]): RunSourceGroup[] {
  const groups = new Map<string, RunSourceGroup>();
  for (const tile of tiles) {
    for (const source of tile.runSources ?? []) {
      const key = runSourceKey(source);
      const group = groups.get(key);
      if (group) {
        if (!group.tiles.includes(tile)) group.tiles.push(tile);
      } else {
        groups.set(key, { source, tiles: [tile] });
      }
    }
  }
  return [...groups.values()];
}

function snapshotCtx(
  base: Ctx,
  snapshots: ReadonlyMap<string, Run[]>,
  errors: ReadonlyMap<string, string>,
  tile: Tile,
): Ctx {
  const runsFor = (source: RunSource) =>
    Promise.resolve(snapshots.get(runSourceKey(source)) ?? []);
  return {
    runs: () => runsFor(runSource(REPO, CI_WORKFLOW, "main")),
    runsFor,
    runSourceProblem: (source) => {
      const key = runSourceKey(source);
      return errors.get(key) ?? (snapshots.has(key) ? undefined : "pending");
    },
    collectAgain: () => collectAgain(tile),
    env: base.env,
  };
}

function sourceLabel(source: RunSource): string {
  return source.repo.split("/").at(-1) ?? source.repo;
}

function withSourceHealth(
  tile: Tile,
  view: TileView,
  snapshots: ReadonlyMap<string, Run[]>,
  errors: ReadonlyMap<string, string>,
): TileView {
  if (tile.reportsSourceProblems) return view;
  const problems: string[] = [];
  for (const source of tile.runSources ?? []) {
    const key = runSourceKey(source);
    const error = errors.get(key);
    if (error) problems.push(`${sourceLabel(source)} ${friendlyError(error)}`);
    else if (!snapshots.has(key)) problems.push(`${sourceLabel(source)} pending`);
  }
  return problems.length ? { ...view, status: "unknown", sub: problems.join(" · ") } : view;
}

async function collectView(
  tile: Tile,
  collectionCtx: Ctx,
  publish?: (view: TileView) => void,
): Promise<TileView> {
  let acceptingIntermediate = true;
  try {
    try {
      return await tile.collect(
        collectionCtx,
        publish && !tile.showOnlyCompletedViews
          ? (intermediate) => {
            if (acceptingIntermediate) publish(intermediate);
          }
          : undefined,
      );
    } finally {
      acceptingIntermediate = false;
    }
  } catch (e) {
    const msg = describeFailure(e);
    console.error(`tile "${tile.label}" failed:`, msg);
    const prev = views.get(tile.label);
    return prev
      ? { ...prev, status: "unknown", sub: friendlyError(msg) }
      : { status: "unknown", value: "—", sub: friendlyError(msg) };
  }
}

function publishViews(collected: { tile: Tile; view: TileView }[], recoveryIsSettled: boolean): void {
  const now = Date.now();
  for (const { tile, view } of collected) {
    views.set(tile.label, view);
    lastRun.set(tile.label, now);
  }
  showChanges(collected.map(({ tile }) => tile.label), now, recoveryIsSettled);
}

// Shows the tiles labeled `labels`, whose views changed at `now`, where they
// are shown: on the dashboard, whose freshness counts only its own tiles, and
// on the live pages, which may show any tile.
function showChanges(
  labels: readonly string[],
  now: number,
  recoveryIsSettled: boolean,
): void {
  updateFaviconRedSince(now, recoveryIsSettled);
  if (labels.some((label) => !PAGE_TILE_LABELS.has(label))) {
    lastChange = now;
    broadcast(dashboardUpdate());
  }
  void pages.render();
}

// A tile publishes an intermediate view when one part of its data is ready
// ahead of the rest, and a chart is drawn from the part that takes longest.
// The view replaces the whole tile, so one that carries no chart keeps the
// chart already on the tile instead of leaving it bare until the collection
// finishes. A completed view carries every part and is taken as it stands,
// so a chart its collection no longer draws leaves the tile.
function withChartOnTile(previous: TileView | undefined, view: TileView): TileView {
  if (view.extra !== undefined || previous?.extra === undefined) return view;
  const { extra, duration, alignChartBottom } = previous;
  return { ...view, extra, duration, alignChartBottom };
}

function publishIntermediateView(tile: Tile, view: TileView): void {
  const now = Date.now();
  views.set(tile.label, withChartOnTile(views.get(tile.label), view));
  showChanges([tile.label], now, false);
}

// One ticker collects every tile that is due (respecting each tile's interval).
// Later ticks skip work that is still running and collect the other due tiles.
export async function tick(tiles: Tile[] = TILES, sourceCtx: Ctx = ctx) {
  const now = Date.now();
  grayStaleTileUpdates(now);
  const sourceGroups = groupRunSources(tiles);
  const sourceTiles = new Set(sourceGroups.flatMap((group) => group.tiles));
  const activeAtTickStart = new Set(activeTileUpdates.keys());
  const dueTiles = tiles.filter((tile) =>
    !sourceTiles.has(tile) &&
    !activeAtTickStart.has(tile.label) &&
    now - (lastRun.get(tile.label) ?? 0) >= tile.intervalMs
  );
  const dueSources = sourceGroups.flatMap((group) => {
    const key = runSourceKey(group.source);
    if (activeRunSourceUpdates.has(key)) return [];
    const changed = changedSources.has(key);
    const due = group.tiles.filter((tile) =>
      changed ||
      now - (lastSourceTileRun.get(runSourceTileKey(group.source, tile)) ?? 0) >= tile.intervalMs
    );
    const free = due.filter((tile) => !activeAtTickStart.has(tile.label));
    // A changed source is fetched at once even when every tile reading it is
    // being collected; they are collected from it once they are free.
    return free.length || changed
      ? [{
        source: group.source,
        tiles: free,
        busy: due.filter((tile) => activeAtTickStart.has(tile.label)),
      }]
      : [];
  });
  const dueActivity = tiles.filter((tile) =>
    tile.collectActivity && !activeActivityUpdates.has(tile.label) &&
    now - (lastActivityRun.get(tile.label) ?? 0) >= tile.intervalMs
  );
  if (!dueTiles.length && !dueSources.length && !dueActivity.length) return;

  for (const tile of dueActivity) activeActivityUpdates.add(tile.label);
  for (const group of dueSources) {
    activeRunSourceUpdates.add(runSourceKey(group.source));
    changedSources.delete(runSourceKey(group.source));
    for (const tile of group.tiles) beginTileUpdate(tile, now);
  }

  const refreshActivity = async (tile: Tile) => {
    let badge = "";
    try {
      if (await tile.collectActivity!(sourceCtx)) {
        badge =
          '<span class="running" title="Workflow queued or running"><span class="rdot"></span>running</span>';
      }
    } catch (error) {
      badge = `<span class="hfacet" title="Workflow activity: ${
        escapeHtml(friendlyError(String(error)))
      }">activity unknown</span>`;
    } finally {
      activeActivityUpdates.delete(tile.label);
      lastActivityRun.set(tile.label, Date.now());
    }
    activityBadges.set(tile.label, badge);
    showChanges([tile.label], Date.now(), false);
  };

  // Source fetches and dependent collections run independently. Each tile
  // keeps the view of the collection that started last.
  const refreshSource = async (group: DueSource) => {
    let released = false;
    try {
      let runs: Run[] | undefined;
      let error: string | undefined;
      try {
        runs = await sourceCtx.runsFor(group.source);
      } catch (e) {
        error = describeFailure(e);
        console.error(`run source ${runSourceKey(group.source)} failed:`, error);
      }

      const key = runSourceKey(group.source);
      if (runs) {
        runSnapshots.set(key, runs);
        runSourceErrors.delete(key);
      } else {
        runSourceErrors.set(key, error ?? "temporarily unavailable");
      }
      const snapshots = new Map(runSnapshots);
      const errors = new Map(runSourceErrors);
      const from: SnapshotsTaken = {
        taken: ++snapshotsTaken,
        base: sourceCtx,
        snapshots,
        errors,
      };
      const collected = await Promise.all(group.tiles.map(async (tile) => {
        const collection = startCollection(tile);
        const view = await collectView(
          tile,
          snapshotCtx(sourceCtx, snapshots, errors, tile),
          (intermediate) => {
            if (!claimPublication(tile, collection)) return;
            publishIntermediateView(
              tile,
              withSourceHealth(tile, intermediate, snapshots, errors),
            );
          },
        );
        return {
          tile,
          collection,
          view: withSourceHealth(tile, view, snapshots, errors),
        };
      }));
      const current = collected.filter(({ tile, collection }) =>
        claimPublication(tile, collection)
      );
      const completedAt = Date.now();
      for (const tile of [...group.tiles, ...group.busy]) {
        lastSourceTileRun.set(runSourceTileKey(group.source, tile), completedAt);
      }
      for (const { tile } of current) rememberPublishedFrom(tile, from);
      for (const tile of group.busy) {
        rememberPublishedFrom(tile, from);
        collectAgainWhenIdle.set(tile.label, () => collectFromPublished(tile));
      }
      activeRunSourceUpdates.delete(runSourceKey(group.source));
      for (const tile of group.tiles) finishTileUpdate(tile);
      released = true;
      publishViews(current, allUpdatesSettled());
      collectAgainIfIdle([...group.tiles, ...group.busy]);
    } finally {
      if (!released) {
        activeRunSourceUpdates.delete(runSourceKey(group.source));
        for (const tile of group.tiles) finishTileUpdate(tile);
      }
      // A delivery that arrived during the fetch is fetched for at once.
      if (changedSources.has(runSourceKey(group.source))) {
        collectChanged(tiles, sourceCtx);
      }
    }
  };

  await Promise.all([
    ...dueTiles.map((tile) => refreshTile(tile, sourceCtx)),
    ...dueSources.map(refreshSource),
    ...dueActivity.map(refreshActivity),
  ]);
}

/**
 * Takes in a delivery of the GitHub webhook relay: every source of `tiles`
 * that it changes is due at once, rather than on its tiles' intervals. A
 * source being fetched already is fetched again once that fetch is
 * published, and the tiles reading a source that are being collected when it
 * is fetched are collected from it once they are free. Returns whether any
 * source is due.
 */
export function onDelivery(
  delivery: GitHubDelivery,
  tiles: Tile[] = TILES,
): boolean {
  let changed = false;
  for (const { source } of groupRunSources(tiles)) {
    if (!changesRunSource(source, delivery)) continue;
    changedSources.add(runSourceKey(source));
    changed = true;
  }
  return changed;
}

// Collects the sources a delivery changed, and every other tile due.
function collectChanged(tiles: Tile[], sourceCtx: Ctx): void {
  tick(tiles, sourceCtx).catch((error) =>
    console.error("dashboard collection failed:", error)
  );
}

/**
 * Clears everything the board has collected — its views, run times, run
 * snapshots, activity badges, and red streak — so that a test sees none of what
 * an earlier test collected. Connected clients and the dashboard message are
 * left as they are. Throws while a collection is still running, because that
 * collection would publish into the board after the reset.
 */
export function resetBoardForTest(): void {
  if (!allUpdatesSettled() || activeActivityUpdates.size) {
    throw new Error("the board cannot be reset while a collection is running");
  }
  views.clear();
  lastRun.clear();
  activityBadges.clear();
  lastActivityRun.clear();
  runSnapshots.clear();
  runSourceErrors.clear();
  lastSourceTileRun.clear();
  changedSources.clear();
  collectionsStarted.clear();
  collectionsPublished.clear();
  publishedFrom.clear();
  collectAgainWhenIdle.clear();
  lastChange = 0;
  faviconRedSince = null;
}

// The drill-down routes the tiles declare, and the pages of tiles shown on
// their own and of the repositories, which read what the board holds now.
const board: Board = {
  tiles: TILES,
  view: (tile) => {
    const view = views.get(tile.label);
    return view && activeTileView(tile, view);
  },
  runs: (source) => {
    const key = runSourceKey(source);
    const runs = runSnapshots.get(key);
    return {
      runs: runs ?? [],
      problem: runSourceErrors.get(key) ?? (runs ? undefined : "pending"),
    };
  },
};
const routes = [
  ...TILES.flatMap((t) => t.routes ?? []),
  ...TILES.flatMap((t) =>
    t.page
      ? [tilePageRoute(t.label, t.page, () =>
        activeTileView(t, views.get(t.label) ?? { status: "unknown" }))]
      : []
  ),
  repoPagesRoute(board, latestCiJobs),
];
const pages = livePages(routes);

// How often the page actually updates, which the client colors the "updated"
// indicator against (fresh up to this, then stale). The server broadcasts when a
// tile is due, but the 15s ticker only notices a tile is due on the tick after its
// interval elapses (and collection latency pushes that to the tick after that), so
// the real cadence for the fastest tile is its interval plus a tick, not the bare
// interval.
const REFRESH_MS = minOf(DASHBOARD_TILES.map((t) => t.intervalMs)) + TICK_MS;

export function page(currentViews: ReadonlyMap<string, TileView> = views): string {
  const update = dashboardUpdate(currentViews);
  return shell(
    update.gridHtml,
    update.ageSeconds,
    REFRESH_MS,
    SERVING_VERSION,
    update.faviconStatus,
    ARRANGEMENTS,
    update.faviconRedSince,
    update.faviconRedAgeMs,
    update.message,
    TILE_PAGES,
  );
}

export async function handle(req: Request): Promise<Response> {
  const url = new URL(req.url);
  if (url.pathname === "/favicon.png") {
    return new Response(faviconPng(url.searchParams.get("status")), {
      headers: {
        "content-type": "image/png",
        "cache-control": "public, max-age=3600",
      },
    });
  }
  if (url.pathname === "/message") {
    if (req.method !== "PUT") {
      return new Response("Method not allowed", {
        status: 405,
        headers: { allow: "PUT" },
      });
    }
    let body: unknown;
    try {
      body = await req.json();
    } catch {
      return Response.json({ error: "Expected a JSON request body." }, {
        status: 400,
      });
    }
    if (
      !isObjectNotArray(body) ||
      typeof (body as { text?: unknown }).text !== "string"
    ) {
      return Response.json({ error: "Message text must be a string." }, {
        status: 400,
      });
    }
    const text = (body as { text: string }).text;
    if (text.length > DASHBOARD_MESSAGE_MAX_LENGTH) {
      return Response.json({
        error:
          `Messages are limited to ${DASHBOARD_MESSAGE_MAX_LENGTH} characters.`,
      }, { status: 400 });
    }
    try {
      dashboardMessage = await dashboardMessageStore.set(text);
    } catch (error) {
      console.error(describeFailure(error));
      return Response.json({ error: "Could not save the dashboard message." }, {
        status: 500,
      });
    }
    broadcast(dashboardUpdate());
    return Response.json(dashboardMessage);
  }
  if (url.pathname === "/events" && url.searchParams.has("page")) {
    return pages.open(url);
  }
  if (url.pathname === "/events") {
    await refreshDashboardMessage();
    let controller: ReadableStreamDefaultController<Uint8Array> | undefined;
    const stream = new ReadableStream<Uint8Array>({
      start(c) {
        controller = c;
        const update = dashboardUpdate();
        clients.add(c);
        sentTo.set(c, update);
        c.enqueue(enc.encode(": connected\n\n"));
        c.enqueue(encodeUpdate(undefined, update));
      },
      cancel() {
        if (controller) clients.delete(controller);
      },
    });
    return new Response(stream, { headers: { "content-type": "text/event-stream", "cache-control": "no-cache" } });
  }
  if (url.pathname === RUNNERS_KEY_PATH) {
    return new Response(runnersFeed.key, {
      headers: {
        "content-type": "text/plain; charset=utf-8",
        "cache-control": "no-store",
      },
    });
  }
  if (url.pathname === RUNNERS_CHANGED_PATH) {
    if (req.method !== "POST") {
      return new Response("Method not allowed", { status: 405, headers: { allow: "POST" } });
    }
    // A browser names the origin of every page that posts, and none of the
    // dashboard's own pages posts here, so a request that names one comes
    // from a page of another site.
    if (req.headers.has("origin")) {
      return new Response("Only tools, not pages, say the runners changed.", { status: 403 });
    }
    runnersFeed.runnersChanged().catch((error) =>
      console.error("runners page: reading the runners again failed:", describeFailure(error))
    );
    return new Response(null, { status: 202 });
  }
  if (url.pathname === RUNNERS_SOCKET_PATH) {
    if (req.headers.get("upgrade")?.toLowerCase() !== "websocket") {
      return new Response("Expected a WebSocket upgrade", { status: 426 });
    }
    return runnersFeed.open(req);
  }
  if (url.pathname === RUNNERS_PATH) {
    return withVersionHeader(
      new Response(runnersPage(SERVING_VERSION), {
        headers: { "content-type": "text/html; charset=utf-8" },
      }),
    );
  }
  if (url.pathname === "/healthz") return Response.json({ ok: views.size > 0, at: lastChange });
  for (const r of routes) {
    if (url.pathname === r.path) {
      return withVersionHeader(await r.handler(req, url));
    }
  }
  // The board answers a read of any other path. A request to change
  // something at a path no route claims has nothing to change, and an answer
  // of 200 would tell its sender that it had.
  if (req.method !== "GET" && req.method !== "HEAD") {
    return new Response("Not found", { status: 404 });
  }
  await refreshDashboardMessage();
  return new Response(page(), { headers: { "content-type": "text/html; charset=utf-8" } });
}

// One turn of the server's clock: tell every connected browser the server is
// still there, then collect whatever tiles are due while every open live page
// is rendered again.
export async function serveTick(
  collect: () => void | Promise<void> = tick,
): Promise<void> {
  heartbeat();
  if (await refreshDashboardMessage()) broadcast(dashboardUpdate());
  await Promise.all([collect(), pages.tick()]);
}

// The side effects: serve, collect once, keep collecting, and follow the
// GitHub webhook relay and the CI runner controller. Running the file starts
// them; importing it does not. Serving comes first, so a port that cannot be
// bound stops the dashboard before it reaches any source. A connection to the
// relay or the controller that cannot be opened is tried again on each tick.
export function start(
  serve: typeof Deno.serve = Deno.serve,
  collect: () => void | Promise<void> = tick,
  webhooks: GitHubWebhooks = githubWebhooks,
  controller: RunnerController = runnerController,
) {
  const server = serve({
    port: PORT,
    onListen: () => console.log(`\n  Dashboard LIVE:  http://localhost:${PORT}\n  ${TILES.length} tiles registered.\n`),
  }, handle);
  if (webhooks !== githubWebhooks || controller !== runnerController) {
    runnersFeed = new RunnersFeed(dashboardRunnersGitHub(), webhooks, SERVING_VERSION, RUNNERS_FILES, controller);
  }
  // Taken in once every other listener, the run lists among them, has taken
  // the delivery in.
  webhooks.listen((delivery) =>
    queueMicrotask(() => {
      if (!onDelivery(delivery)) return;
      Promise.resolve(collect()).catch((error) =>
        console.error("dashboard collection failed:", error)
      );
    })
  );
  void webhooks.connect();
  void controller.connect();
  collect();
  // Returned so a caller can run one turn of the clock on demand.
  const onTick = () => {
    void webhooks.connect();
    void controller.connect();
    runnersFeed.tick().catch((error) =>
      console.error("runners page: keeping it current failed:", error)
    );
    return serveTick(collect);
  };
  const timer = setInterval(onTick, TICK_MS);
  return { timer, server, onTick };
}

// Running the file boots; importing it (the tests do) boots nothing.
if (import.meta.main) start();
