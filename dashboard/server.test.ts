/**
 * Tests for the generic runtime: the ticker, the SSE fan-out, the routes, and
 * the page. Importing server.ts neither serves nor collects, so nothing here
 * binds a port or reaches a source; the tiles are stand-ins with a canned
 * collect(), carrying the labels the real registry uses so their views reach
 * the page.
 */

import {
  assert,
  assertEquals,
  assertMatch,
  assertRejects,
  assertStringIncludes,
} from "@std/assert";
import { expect } from "@std/expect";
import { FakeTime } from "@std/testing/time";
import { fromFileUrl, join } from "@std/path";
import type { GitHubDelivery } from "@commonfabric/github-webhooks/relay";
import {
  broadcast,
  clients,
  type DashboardEvent,
  handle,
  heartbeat,
  nextFaviconRedSince,
  onDelivery,
  page,
  resetBoardForTest,
  serveTick,
  start,
  tick,
} from "./server.ts";
import {
  CI_WORKFLOW,
  CFS_CI_WORKFLOW,
  CFS_REPO,
  LABS_DATASET,
  PORT,
  REPO,
} from "./config.ts";
import { TILES } from "./registry.ts";
import { github } from "./lib.ts";
import {
  type Ctx,
  type Run,
  runSource,
  type RunSource,
  type Tile,
  type TileView,
} from "./types.ts";
import { DASHBOARD_MESSAGE_LIFETIME_MS } from "./dashboard-message.ts";
import { GitHubWebhooks } from "./github-webhooks.ts";
import { RunnerController } from "./runner-controller.ts";
import { FakeController } from "./test/runner-controller.ts";
import { FakeRelay, workflowRunPayload } from "./test/webhook-relay.ts";
import { dashboardCacheFile } from "./history-files.ts";
import { SERVING_VERSION, VERSION_HEADER } from "./version.ts";
import { receivedText } from "./sent-text.ts";
import {
  sampleManifest,
} from "@commonfabric/test-support/records";
import { afterEach, beforeEach, describe, it, test } from "@commonfabric/test-support/test";
import {
  MANIFEST_SHARE_MS,
  selectionPrefix,
} from "./test-selection-manifest.ts";

const req = (path: string) => new Request(`http://localhost${path}`);

// Registers a test that starts from a board nothing has collected into, so that
// it sees none of the views, run times, and red streak an earlier test left.
// The reset after the test fails the test that left a collection running.
function boardTest(name: string, fn: () => void | Promise<void>): void {
  test(name, async () => {
    resetBoardForTest();
    await fn();
    resetBoardForTest();
  });
}

// intervalMs 0 keeps a stand-in due on every tick.
function fake(label: string, collect: () => TileView | Promise<TileView>, intervalMs = 0): Tile {
  return { label, intervalMs, collect: () => Promise.resolve(collect()) };
}

function sourceRun(id: number, title: string): Run {
  return {
    id,
    status: "completed",
    conclusion: "success",
    run_attempt: 1,
    event: "push",
    head_sha: `sha-${id}`,
    display_title: title,
    created_at: new Date(Date.now() - id * 60_000).toISOString(),
    run_started_at: new Date(Date.now() - id * 60_000).toISOString(),
    updated_at: new Date().toISOString(),
    html_url: "",
    head_commit: { message: title },
  };
}

function deferred<T>() {
  let resolve = (_value: T) => {};
  let reject = (_reason: unknown) => {};
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

function sourceTile(
  label: string,
  runSources: readonly RunSource[],
): Tile {
  return {
    label,
    intervalMs: 0,
    runSources,
    async collect(ctx): Promise<TileView> {
      const snapshots = await Promise.all(runSources.map((source) => ctx.runsFor(source)));
      const titles = snapshots.flat().map((run) => run.display_title);
      return { status: "good", value: titles.join(", ") || "empty" };
    },
  };
}

const dec = new TextDecoder();
async function chunk(r: ReadableStreamDefaultReader<Uint8Array>): Promise<string> {
  const { value, done } = await r.read();
  assert(!done, "the event stream ended");
  return dec.decode(value);
}

interface TestUpdate {
  gridHtml: string;
  ageSeconds: number;
  shellVersion: string;
  faviconStatus: "good" | "warn" | "bad";
  faviconRedSince: number | null;
  faviconRedAgeMs: number | null;
  message: { text: string; updatedAt: number | null; revision: number };
}

// Reads the updates one client is sent, in the order it is sent them, each
// with its markup whole. A client's first update carries the whole markup, and
// each later one the edits from the markup of the update before.
function updateReader(): (event: string) => TestUpdate {
  let held: TestUpdate | undefined;
  return (event) => {
    assertStringIncludes(event, "event: update\n");
    const sent: DashboardEvent = JSON.parse(event.match(/^data: (.*)$/m)?.[1] ?? "");
    if (!held) {
      assertEquals(typeof sent.gridHtml, "string", "a first update sends the grid whole");
    }
    held = {
      ...sent,
      gridHtml: receivedText(held?.gridHtml ?? "", sent.gridHtml),
    };
    return held;
  };
}

// The rendered markup for one tile, found by its label, leaving out the copies
// of it a grid arrangement can show. The returned string starts with the
// tile's status classes.
function tileHtml(label: string, html = page()): string {
  const attribute = `" data-tile-label="${label}"`;
  const parts = html.split(/<(?:div|a) class="tile /);
  const hit = parts.filter((p) => {
    const at = p.indexOf(attribute);
    return at !== -1 && at === p.indexOf('"') &&
      !p.startsWith(" data-tile-copy=", at + attribute.length);
  });
  assertEquals(hit.length, 1, `expected exactly one tile labeled "${label}"`);
  assertStringIncludes(hit[0], `</span> ${label}<span class="spacer">`);
  return hit[0];
}

function faviconRedSinceInPage(): string {
  const match = page().match(/let faviconServerRedSince = ([^;]+);/);
  assert(match, "the page includes the server red timestamp");
  return match[1];
}

// Resolve on a published state, independently of any other pending collection.
function observeUpdate(matches: () => boolean) {
  const observed = deferred<void>();
  const client = {
    enqueue() {
      if (matches()) observed.resolve();
    },
  } as unknown as ReadableStreamDefaultController<Uint8Array>;
  clients.add(client);
  return {
    promise: observed.promise,
    [Symbol.dispose]: () => clients.delete(client),
  };
}

boardTest("healthz: not ok until the board has collected something", async () => {
  // Nothing has been collected yet, so the probe an external uptime check reads
  // must not claim the board is up.
  const res = await handle(req("/healthz"));
  assertEquals(res.status, 200);
  assertEquals(await res.json(), { ok: false, at: 0 });

  await tick([fake("ci", () => ({ status: "good", value: "passing" }))]);
  const collected = await (await handle(req("/healthz"))).json();
  assertEquals(collected.ok, true);
  assert(collected.at > 0, "collecting stamps the board's last change");
});

boardTest("registered tiles render before their first collection completes", async () => {
  const html = page(new Map());
  for (const tile of TILES) {
    const placeholder = tileHtml(
      tile.label,
      tile.page ? await (await handle(req(tile.page.path))).text() : html,
    );
    assert(placeholder.startsWith(`unknown"`), placeholder);
    assert(!placeholder.includes(`class="big`), "a placeholder has no headline");
  }
});

boardTest("the page carries further copies of the placeholder alone, which fills up to three cells", () => {
  const copies = [...page(new Map()).matchAll(/data-tile-label="([^"]*)" data-tile-copy="(\d+)" inert/g)]
    .map(([, label, copy]) => `${label} ${copy}`);
  assertEquals(copies, ["your metric here 1", "your metric here 2"]);
});

boardTest("a tile with a page of its own is shown there, and the dashboard links to it", async () => {
  const shown = TILES.filter((tile) => tile.page);
  assertEquals(shown.map(({ label }) => label), ["recent commits"]);
  await tick([fake("recent commits", () => ({ status: "bad", value: "on its page" }))]);

  const dashboard = page();
  assert(!dashboard.includes(`data-tile-label="recent commits"`), "the dashboard leaves it out");
  assertStringIncludes(dashboard, `<a class="pill" href="/commits">≡ Recent commits</a>`);
  // Its color is its page's, and leaves the dashboard's favicon alone.
  assertStringIncludes(dashboard, `href="/favicon.png?status=good&`);

  const res = await handle(req("/commits"));
  assertEquals(res.status, 200);
  assertEquals(res.headers.get(VERSION_HEADER), SERVING_VERSION);
  const html = await res.text();
  assertStringIncludes(html, "<title>Recent commits</title>");
  assertStringIncludes(html, `<a class="back" href="/">← dashboard</a>`);
  assertStringIncludes(html, `href="/favicon.png?status=bad&`);
  assert(tileHtml("recent commits", html).startsWith(`bad"`));
  assertStringIncludes(tileHtml("recent commits", html), "on its page");
  // A legend under the tile says what each mark a row opens with means.
  assertStringIncludes(
    html,
    `<p class="note"><span class="key"><span class="dot green"></span>passed</span>`,
  );
  assert(html.indexOf(`id="tile-page"`) < html.indexOf(`<p class="note">`));
  // The page keeps its times in the reader's time zone as it updates.
  assertStringIncludes(html, `addEventListener("live-page-update"`);
});

boardTest("favicon: serves distinct status PNGs and defaults unknown requests to green", async () => {
  const signature = new Uint8Array([
    0x89,
    0x50,
    0x4e,
    0x47,
    0x0d,
    0x0a,
    0x1a,
    0x0a,
  ]);
  const encoded: string[] = [];
  for (const status of ["good", "warn", "bad", "bad-crying"]) {
    const res = await handle(req(`/favicon.png?status=${status}`));
    assertEquals(res.headers.get("content-type"), "image/png");
    assertEquals(res.headers.get("cache-control"), "public, max-age=3600");
    const png = new Uint8Array(await res.arrayBuffer());
    assertEquals(png.slice(0, signature.length), signature);
    encoded.push(png.toBase64());
  }
  assertEquals(new Set(encoded).size, 4, "each face has its own raster icon");

  const unknown = new Uint8Array(
    await (await handle(req("/favicon.png?status=unknown"))).arrayBuffer(),
  );
  assertEquals(unknown.toBase64(), encoded[0], "an unsupported status stays green");
});

boardTest("favicon: continuous red keeps its start time and recovery resets it", () => {
  assertEquals(nextFaviconRedSince(null, "good", 1_000), null);
  assertEquals(nextFaviconRedSince(null, "bad", 2_000), 2_000);
  assertEquals(nextFaviconRedSince(2_000, "bad", 3_000), 2_000);
  assertEquals(nextFaviconRedSince(2_000, "warn", 4_000), null);
  assertEquals(nextFaviconRedSince(null, "bad", 5_000), 5_000);
});

boardTest("per-collector updates keep a red handoff's incident age", async () => {
  const modelBad: TileView = {
    status: "bad",
    value: "failed",
  };
  const modelGood: TileView = {
    status: "good",
    value: "passing",
  };
  const gcpGood: TileView = {
    status: "good",
    value: "passing",
  };
  const gcpBad: TileView = {
    status: "bad",
    value: "failed",
  };
  await tick([
    fake("model spend", () => modelBad),
    fake("cloud spend", () => gcpGood),
  ]);
  const redSince = faviconRedSinceInPage();
  assert(redSince !== "null");

  let release = (_: TileView) => {};
  let published = () => {};
  const firstUpdate = new Promise<void>((resolve) => published = resolve);
  const client = {
    enqueue() {
      published();
    },
  } as unknown as ReadableStreamDefaultController<Uint8Array>;
  clients.add(client);
  const handoff = tick([
    fake("model spend", () => modelGood),
    fake("cloud spend", () => new Promise<TileView>((resolve) => release = resolve)),
  ]);
  try {
    await firstUpdate;
    assert(tileHtml("model spend").startsWith(`good"`));
    assert(tileHtml("cloud spend").startsWith(`good"`));
    assertEquals(faviconRedSinceInPage(), redSince);
  } finally {
    clients.delete(client);
    release(gcpBad);
    await handoff;
  }
  assert(tileHtml("model spend").startsWith(`good"`));
  assert(tileHtml("cloud spend").startsWith(`bad"`));
  assertEquals(faviconRedSinceInPage(), redSince);

  await tick([
    fake("model spend", () => modelGood),
    fake("cloud spend", () => gcpGood),
  ]);
  assertEquals(faviconRedSinceInPage(), "null");
});

boardTest("simultaneous collector completions keep a red handoff's incident age", async () => {
  const realNow = Date.now;
  const startedAt = realNow() + 1_000;
  let now = startedAt;
  Date.now = () => now;
  const modelGood: TileView = {
    status: "good",
    value: "passing",
  };
  const modelBad: TileView = {
    status: "bad",
    value: "failed",
  };
  const gcpGood: TileView = {
    status: "good",
    value: "passing",
  };
  const gcpBad: TileView = {
    status: "bad",
    value: "failed",
  };
  const model = deferred<TileView>();
  const gcp = deferred<TileView>();
  let handoff: Promise<void> | undefined;
  try {
    await tick([
      fake("model spend", () => modelBad),
      fake("cloud spend", () => gcpGood),
    ]);
    const redSince = faviconRedSinceInPage();
    assertEquals(redSince, String(startedAt));

    now = startedAt + 1_000;
    handoff = tick([
      fake("model spend", () => model.promise),
      fake("cloud spend", () => gcp.promise),
    ]);
    model.resolve(modelGood);
    gcp.resolve(gcpBad);
    await handoff;

    assertEquals(faviconRedSinceInPage(), redSince);
  } finally {
    model.resolve(modelGood);
    gcp.resolve(gcpGood);
    await handoff;
    await tick([
      fake("model spend", () => modelGood),
      fake("cloud spend", () => gcpGood),
    ]);
    Date.now = realNow;
  }
});

boardTest("a tile on a page of its own keeps its last good view there through failures", async () => {
  const commits = async () => tileHtml("recent commits", await (await handle(req("/commits"))).text());
  await tick([fake("recent commits", () => {
    throw new Error("HTTP 404: Not Found");
  })]);
  const firstFailure = await commits();
  assert(firstFailure.startsWith(`unknown"`));
  assertStringIncludes(firstFailure, `<p class="big unknown">—</p>`);
  assertStringIncludes(firstFailure, `<p class="sub" title="not found">not found</p>`);

  const good: TileView = { status: "good", value: "passing", sub: "10 runs" };
  await tick([fake("recent commits", () => good)]);
  assert((await commits()).startsWith(`good"`));

  await tick([fake("recent commits", () => {
    throw new Error("error sending request for url");
  })]);
  const html = await commits();
  assert(html.startsWith(`unknown"`));
  assertStringIncludes(
    html,
    `<p class="big unknown">passing</p>`,
  );
  assertStringIncludes(
    html,
    `<p class="sub" title="source unreachable">source unreachable</p>`,
  );
});

boardTest("the ticker leaves a tile alone until its interval has elapsed", async () => {
  let collects = 0;
  const t = fake("interval probe", () => {
    collects++;
    return { status: "good", value: "passing" };
  }, 600_000);
  await tick([t]);
  assertEquals(collects, 1);
  const at = (await (await handle(req("/healthz"))).json()).at;
  assert(at > 0, "collecting stamps the board's last change");

  await tick([t]); // nothing is due this time
  assertEquals(collects, 1, "the tile is not re-collected inside its interval");
  assertEquals((await (await handle(req("/healthz"))).json()).at, at, "and nothing is reported as changed");
});

boardTest("an update still running after one minute stays gray until it completes", async () => {
  const realNow = Date.now;
  const realError = console.error;
  const errors: string[] = [];
  console.error = (...parts: unknown[]) => errors.push(parts.map(String).join(" "));
  const startedAt = realNow() + 10_000;
  let now = startedAt;
  Date.now = () => now;
  const lastView: TileView = {
    status: "good",
    value: "last value",
    sub: "last detail",
    extra: "<span>last chart</span>",
  };
  const finalView: TileView = {
    status: "good",
    value: "fresh value",
    sub: "fresh detail",
    extra: "<span>fresh chart</span>",
  };
  const final = deferred<TileView>();
  let publishIntermediate = (_view: TileView) => {};
  const tile: Tile = {
    label: "model spend",
    intervalMs: 0,
    async collect(_ctx, publish) {
      publishIntermediate = publish ?? publishIntermediate;
      return await final.promise;
    },
  };
  const messages: string[] = [];
  const client = {
    enqueue(value: Uint8Array) {
      messages.push(dec.decode(value));
    },
  } as unknown as ReadableStreamDefaultController<Uint8Array>;
  let collection: Promise<void> | undefined;
  try {
    await tick([fake("model spend", () => lastView)]);
    now++;
    collection = tick([tile]);
    clients.add(client);

    now += 59_999;
    await tick([tile]);
    assert(tileHtml("model spend").startsWith(`good"`));
    assertEquals(messages.length, 0);

    now++;
    await tick([tile]);
    const stale = tileHtml("model spend");
    assert(stale.startsWith(`unknown"`));
    assertStringIncludes(stale, "last value");
    assertStringIncludes(stale, "refresh still pending");
    assertStringIncludes(stale, "last chart");
    assertEquals(messages.length, 1, "the stale transition is published");
    assertEquals(errors, [
      'dashboard refresh still pending: tiles "model spend" (60000 ms); ' +
      "active run sources none; active GitHub operations none",
    ]);

    now += 15_000;
    await tick([tile]);
    assertEquals(messages.length, 1, "later ticks do not repeat the stale transition");

    publishIntermediate({
      status: "good",
      value: "new cached value",
      sub: "new cached detail",
      extra: "<span>new cached chart</span>",
    });
    const intermediate = tileHtml("model spend");
    assert(intermediate.startsWith(`unknown"`));
    assertStringIncludes(intermediate, "new cached value");
    assertStringIncludes(intermediate, "refresh still pending");
    assertStringIncludes(intermediate, "new cached chart");

    final.resolve(finalView);
    await collection;
    const fresh = tileHtml("model spend");
    assert(fresh.startsWith(`good"`));
    assertStringIncludes(fresh, "fresh value");
    assertStringIncludes(fresh, "fresh detail");
  } finally {
    clients.delete(client);
    final.resolve(finalView);
    try {
      await collection;
    } finally {
      Date.now = realNow;
      console.error = realError;
    }
  }
});

boardTest("an intermediate view with no chart keeps the chart on the tile", async () => {
  const charted: TileView = {
    status: "good",
    value: "last value",
    extra: "<span>last chart</span>",
    duration: 3_600_000,
    alignChartBottom: true,
  };
  const final = deferred<TileView>();
  let publishIntermediate = (_view: TileView) => {};
  const tile: Tile = {
    label: "labs flakes",
    intervalMs: 0,
    collect(_ctx, publish) {
      publishIntermediate = publish ?? publishIntermediate;
      return final.promise;
    },
  };
  await tick([fake("labs flakes", () => charted)]);
  const collection = tick([tile]);
  try {
    publishIntermediate({
      status: "good",
      value: "headline ahead of the chart",
    });
    const intermediate = tileHtml("labs flakes");
    expect(intermediate).toContain("headline ahead of the chart");
    expect(intermediate).toContain("last chart");
    expect(intermediate).toContain("1 hour");

    // A chart the intermediate view brings of its own is the one to show.
    publishIntermediate({
      status: "good",
      value: "headline with a chart",
      extra: "<span>its own chart</span>",
    });
    const carried = tileHtml("labs flakes");
    expect(carried).toContain("its own chart");
    expect(carried).not.toContain("last chart");
  } finally {
    final.resolve({ status: "good", value: "complete" });
    await collection;
  }
  // The completed view has every part, so a tile it leaves chartless is one.
  const complete = tileHtml("labs flakes");
  expect(complete).toContain("complete");
  expect(complete).not.toContain("last chart");
  expect(complete).not.toContain("its own chart");
});

boardTest("a stale source log names its active GitHub operation", async () => {
  const realNow = Date.now;
  const realFetch = globalThis.fetch;
  const realError = console.error;
  const realWarn = console.warn;
  const realToken = Deno.env.get("GH_TOKEN");
  let now = realNow();
  Date.now = () => now;
  const errors: string[] = [];
  const warnings: string[] = [];
  console.error = (...parts: unknown[]) => errors.push(parts.map(String).join(" "));
  console.warn = (...parts: unknown[]) => warnings.push(parts.map(String).join(" "));
  const response = deferred<Response>();
  const requested = deferred<void>();
  globalThis.fetch = () => {
    requested.resolve();
    return response.promise;
  };
  Deno.env.set("GH_TOKEN", "test-token");
  const source = runSource("test/github-diagnostic", "ci.yml", "main");
  const sourceCtx: Ctx = {
    runs: () => sourceCtx.runsFor(source),
    async runsFor() {
      const body = await github<{ workflow_runs: Run[] }>(
        "repos/test/github-diagnostic/actions/runs/1",
      );
      return body.workflow_runs;
    },
    env: () => undefined,
  };
  const tile = sourceTile("GitHub diagnostic", [source]);
  let refresh: Promise<void> | undefined;
  try {
    refresh = tick([tile], sourceCtx);
    await requested.promise;
    now += 60_000;
    await tick([tile], sourceCtx);
    assertEquals(errors.length, 1);
    assertStringIncludes(errors[0], 'tiles "GitHub diagnostic" (60000 ms)');
    assertStringIncludes(errors[0], "active run sources test/github-diagnostic ci.yml");
    assertStringIncludes(
      errors[0],
      "repos/test/github-diagnostic/actions/runs/1 (requesting GitHub, 60000 ms)",
    );
  } finally {
    response.resolve(Response.json({ workflow_runs: [] }));
    try {
      await refresh;
      assertEquals(warnings.length, 1);
      assertStringIncludes(
        warnings[0],
        "for repos/test/github-diagnostic/actions/runs/1 completed slowly after 60000 ms",
      );
    } finally {
      Date.now = realNow;
      globalThis.fetch = realFetch;
      console.error = realError;
      console.warn = realWarn;
      if (realToken === undefined) Deno.env.delete("GH_TOKEN");
      else Deno.env.set("GH_TOKEN", realToken);
    }
  }
});

boardTest("a completed-views-only tile suppresses intermediate views and keeps its settled color", async () => {
  const realNow = Date.now;
  const startedAt = realNow() - 61_000;
  let now = startedAt;
  Date.now = () => now;
  const lastView: TileView = {
    status: "bad",
    value: "failed",
    sub: "last completed result",
  };
  const finalView: TileView = {
    status: "warn",
    value: "slower",
    sub: "new completed result",
  };
  const final = deferred<TileView>();
  let receivedPublisher = false;
  const tile: Tile = {
    label: "all benchmarks",
    intervalMs: 0,
    showOnlyCompletedViews: true,
    async collect(_ctx, publish) {
      receivedPublisher = publish !== undefined;
      return await final.promise;
    },
  };
  const messages: string[] = [];
  const client = {
    enqueue(value: Uint8Array) {
      messages.push(dec.decode(value));
    },
  } as unknown as ReadableStreamDefaultController<Uint8Array>;
  let collection: Promise<void> | undefined;
  try {
    await tick([fake("all benchmarks", () => lastView)]);
    clients.add(client);
    now++;
    collection = tick([tile]);

    expect(receivedPublisher).toBe(false);
    assert(tileHtml("all benchmarks").startsWith(`bad"`));
    expect(messages).toEqual([]);

    now += 60_000;
    await tick([tile]);
    assert(tileHtml("all benchmarks").startsWith(`bad"`));
    expect(tileHtml("all benchmarks")).toContain("refresh still pending");
    expect(messages).toHaveLength(1);

    final.resolve(finalView);
    await collection;
    assert(tileHtml("all benchmarks").startsWith(`warn"`));
    expect(messages).toHaveLength(2);
  } finally {
    clients.delete(client);
    final.resolve(finalView);
    try {
      await collection;
    } finally {
      Date.now = realNow;
    }
  }
});

boardTest("the board refuses a reset while a collection is still running", async () => {
  await tick([fake("model spend", () => ({ status: "bad", value: "failed" }))]);
  const slow = deferred<TileView>();
  const collection = tick([fake("model spend", () => slow.promise)]);
  try {
    expect(() => resetBoardForTest()).toThrow(
      "the board cannot be reset while a collection is running",
    );
    assert(tileHtml("model spend").startsWith(`bad"`), "the refused reset kept the collected view");
  } finally {
    slow.resolve({ status: "good", value: "passing" });
    await collection;
  }
  assert(tileHtml("model spend").startsWith(`good"`));
  resetBoardForTest();
  assert(tileHtml("model spend").startsWith(`unknown"`), "the reset cleared the collected view");
});

boardTest("overlapping ticks skip a tile already updating and collect other due tiles", async () => {
  const slow = deferred<TileView>();
  let duplicateCollects = 0;
  let otherCollects = 0;
  const first = tick([fake("overlap slow", () => slow.promise)]);
  try {
    await tick([
      fake("overlap slow", () => {
        duplicateCollects++;
        return { status: "good" };
      }),
      fake("overlap fast", () => {
        otherCollects++;
        return { status: "good" };
      }),
    ]);

    assertEquals(duplicateCollects, 0, "the updating tile is not collected twice");
    assertEquals(otherCollects, 1, "another due tile is still collected");
  } finally {
    slow.resolve({ status: "good" });
    await first;
  }
});

boardTest("overlapping ticks skip an updating run source and refresh another source", async () => {
  const slowSource = runSource("test/overlap-slow", "ci.yml", "main");
  const fastSource = runSource("test/overlap-fast", "ci.yml", "main");
  const slowRuns = deferred<Run[]>();
  let slowFetches = 0;
  let fastFetches = 0;
  let slowCollections = 0;
  let fastCollections = 0;
  const sourceCtx: Ctx = {
    runs: () => slowRuns.promise,
    runsFor: ({ repo }) => {
      if (repo === slowSource.repo) {
        slowFetches++;
        return slowRuns.promise;
      }
      fastFetches++;
      return Promise.resolve([]);
    },
    env: () => undefined,
  };
  const slowTile: Tile = {
    label: "overlap source slow",
    intervalMs: 0,
    runSources: [slowSource],
    collect: () => {
      slowCollections++;
      return Promise.resolve({ status: "good" });
    },
  };
  const fastTile: Tile = {
    label: "overlap source fast",
    intervalMs: 0,
    runSources: [fastSource],
    collect: () => {
      fastCollections++;
      return Promise.resolve({ status: "good" });
    },
  };
  const first = tick([slowTile], sourceCtx);

  try {
    await tick([slowTile, fastTile], sourceCtx);
    assertEquals(slowFetches, 1, "the updating source is not fetched twice");
    assertEquals(slowCollections, 0, "the slow source has not completed");
    assertEquals(fastFetches, 1, "another due source is fetched");
    assertEquals(fastCollections, 1, "another source's tile is collected");
  } finally {
    slowRuns.resolve([]);
    await first;
  }
  assertEquals(slowCollections, 1);
});

boardTest("an unexpected standalone collection failure releases the tile for its next refresh", async () => {
  let collections = 0;
  const unreadable: TileView = {
    get status(): TileView["status"] {
      throw new Error("standalone view cannot be copied");
    },
  };
  const tile: Tile = {
    label: "standalone cleanup probe",
    intervalMs: 0,
    collect(_ctx, publish): Promise<TileView> {
      collections++;
      if (collections === 1) {
        publish?.(unreadable);
        throw new Error("standalone collection failed");
      }
      return Promise.resolve({ status: "good" });
    },
  };

  await assertRejects(
    () => tick([tile]),
    Error,
    "standalone view cannot be copied",
  );
  await tick([tile]);
  assertEquals(collections, 2, "the failed update no longer keeps the tile active");
});

boardTest("an unexpected source collection failure releases its source and tiles", async () => {
  const source = runSource("test/source-cleanup", "ci.yml", "main");
  let fetches = 0;
  let collections = 0;
  const unreadable: TileView = {
    get status(): TileView["status"] {
      throw new Error("source view cannot be copied");
    },
  };
  const sourceCtx: Ctx = {
    runs: () => Promise.resolve([]),
    runsFor: () => {
      fetches++;
      return Promise.resolve([]);
    },
    env: () => undefined,
  };
  const tile: Tile = {
    label: "source cleanup probe",
    intervalMs: 0,
    runSources: [source],
    collect(_ctx, publish): Promise<TileView> {
      collections++;
      if (collections === 1) {
        publish?.(unreadable);
        throw new Error("source collection failed");
      }
      return Promise.resolve({ status: "good" });
    },
  };

  await assertRejects(
    () => tick([tile], sourceCtx),
    Error,
    "source view cannot be copied",
  );
  await tick([tile], sourceCtx);
  assertEquals(fetches, 2, "the failed update no longer keeps the source active");
  assertEquals(collections, 2, "the failed update no longer keeps the tile active");
});

boardTest("a multi-source tile stays active until every source update completes", async () => {
  const realNow = Date.now;
  let now = realNow() + 20_000;
  Date.now = () => now;
  const slowSource = runSource("test/multi-source-slow", "ci.yml", "main");
  const fastSource = runSource("test/multi-source-fast", "ci.yml", "main");
  const slowRuns = deferred<Run[]>();
  const fastRuns = deferred<Run[]>();
  let slowFetches = 0;
  let fastFetches = 0;
  let collections = 0;
  const sourceCtx: Ctx = {
    runs: () => slowRuns.promise,
    runsFor: ({ repo }) => {
      if (repo === slowSource.repo) {
        slowFetches++;
        return slowRuns.promise;
      }
      fastFetches++;
      return fastRuns.promise;
    },
    env: () => undefined,
  };
  const tile: Tile = {
    label: "github users",
    intervalMs: 0,
    runSources: [slowSource, fastSource],
    collect: () => {
      collections++;
      return Promise.resolve({
        status: "good",
        value: "fresh source value",
      });
    },
  };
  let first: Promise<void> | undefined;
  let client: ReadableStreamDefaultController<Uint8Array> | undefined;

  try {
    await tick([fake("github users", () => ({
      status: "good",
      value: "last source value",
    }))]);
    now++;
    first = tick([tile], sourceCtx);

    now += 60_000;
    await tick([tile], sourceCtx);
    const stale = tileHtml("github users");
    assert(stale.startsWith(`unknown"`));
    assertStringIncludes(stale, "last source value");
    assertStringIncludes(stale, "refresh still pending");

    let published = () => {};
    const firstPublication = new Promise<void>((resolve) => published = resolve);
    client = {
      enqueue() {
        published();
      },
    } as unknown as ReadableStreamDefaultController<Uint8Array>;
    clients.add(client);
    fastRuns.resolve([]);
    await firstPublication;
    assertEquals(collections, 1, "the ready source collected the tile");
    const partiallyComplete = tileHtml("github users");
    assert(partiallyComplete.startsWith(`unknown"`));
    assertStringIncludes(partiallyComplete, "fresh source value");
    assertStringIncludes(partiallyComplete, "refresh still pending");

    await tick([tile], sourceCtx);
    assertEquals(slowFetches, 1, "the pending source was not fetched again");
    assertEquals(fastFetches, 1, "the completed source still skips the active tile");
  } finally {
    if (client) clients.delete(client);
    slowRuns.resolve([]);
    fastRuns.resolve([]);
    try {
      await first;
    } finally {
      Date.now = realNow;
    }
  }
  assertEquals(collections, 2, "the pending source completes its original collection");
  const complete = tileHtml("github users");
  assert(complete.startsWith(`good"`));
  assertStringIncludes(complete, "fresh source value");
});

boardTest("each completed collection is published while slower tiles are still running", async () => {
  const messages: string[] = [];
  let firstPublished = (_message: string) => {};
  const firstUpdate = new Promise<string>((resolve) => firstPublished = resolve);
  const client = {
    enqueue(value: Uint8Array) {
      const message = dec.decode(value);
      messages.push(message);
      if (messages.length === 1) firstPublished(message);
    },
  } as unknown as ReadableStreamDefaultController<Uint8Array>;
  const slow = deferred<TileView>();
  const read = updateReader();
  clients.add(client);
  const collection = tick([
    fake("ci", () => ({ status: "good", value: "fast" })),
    fake("dau", () => slow.promise),
  ]);
  try {
    const first = read(await firstUpdate).gridHtml;
    assertEquals(messages.length, 1);
    assertStringIncludes(tileHtml("ci", first), "fast");
    assert(!tileHtml("dau", first).includes("slow"));
    slow.resolve({ status: "good", value: "slow" });
    await collection;
  } finally {
    clients.delete(client);
    slow.resolve({ status: "good", value: "slow" });
    await collection;
  }
  assertEquals(messages.length, 2);
  assertStringIncludes(tileHtml("dau", read(messages[1]).gridHtml), "slow");
});

boardTest("each run source publishes its dependent tiles as one batch", async () => {
  const labsSource = runSource("test/labs-incremental", "ci.yml", "main");
  const loomSource = runSource("test/loom-incremental", "ci.yml", "main");
  const labs = deferred<Run[]>();
  const loom = deferred<Run[]>();
  const sourceCtx: Ctx = {
    runs: () => labs.promise,
    runsFor: ({ repo }) => repo === labsSource.repo ? labs.promise : loom.promise,
    env: () => undefined,
  };
  const tiles = [
    sourceTile("ci", [labsSource]),
    sourceTile("labs ci trust", [labsSource]),
    sourceTile("dau", [loomSource]),
    sourceTile("cfs ci trust", [loomSource]),
    sourceTile("github users", [labsSource, loomSource]),
  ];

  const messages: string[] = [];
  const waiting: ((message: string) => void)[] = [];
  const nextMessage = () => new Promise<string>((resolve) => waiting.push(resolve));
  const client = {
    enqueue(value: Uint8Array) {
      const message = dec.decode(value);
      messages.push(message);
      waiting.shift()?.(message);
    },
  } as unknown as ReadableStreamDefaultController<Uint8Array>;
  const read = updateReader();
  clients.add(client);
  const refresh = tick(tiles, sourceCtx);
  try {
    const firstMessage = nextMessage();
    labs.resolve([sourceRun(1, "labs new")]);
    const first = read(await firstMessage);
    assertStringIncludes(tileHtml("ci", first.gridHtml), "labs new");
    assertStringIncludes(tileHtml("labs ci trust", first.gridHtml), "labs new");
    assert(!tileHtml("dau", first.gridHtml).includes("loom new"));
    assertStringIncludes(tileHtml("github users", first.gridHtml), "labs new");
    assertStringIncludes(first.gridHtml, "loom-incremental pending");
    assertEquals(messages.length, 1, "one source arrival produces one broadcast");

    const secondMessage = nextMessage();
    loom.resolve([sourceRun(2, "loom new")]);
    const second = read(await secondMessage);
    assertStringIncludes(tileHtml("dau", second.gridHtml), "loom new");
    assertStringIncludes(tileHtml("cfs ci trust", second.gridHtml), "loom new");
    assertStringIncludes(second.gridHtml, "labs new, loom new");
    assert(!second.gridHtml.includes("pending"));
    assertEquals(messages.length, 2, "the second source produces the second broadcast");
    await refresh;
  } finally {
    clients.delete(client);
    labs.resolve([]);
    loom.resolve([]);
    await refresh;
  }
});

boardTest("a ready source publishes while an older combined collection is still running", async () => {
  const realNow = Date.now;
  let now = realNow() + 30_000;
  const labsSource = runSource("test/labs-independent", "ci.yml", "main");
  const loomSource = runSource("test/loom-independent", "ci.yml", "main");
  const labs = deferred<Run[]>();
  const loom = deferred<Run[]>();
  const oldCollection = deferred<void>();
  let started = () => {};
  const oldCollectionStarted = new Promise<void>((resolve) => started = resolve);
  let publishOld = (_view: TileView) => {};
  const sourceCtx: Ctx = {
    runs: () => labs.promise,
    runsFor: ({ repo }) => repo === labsSource.repo ? labs.promise : loom.promise,
    env: () => undefined,
  };
  const combined: Tile = {
    label: "github users",
    intervalMs: 0,
    runSources: [labsSource, loomSource],
    async collect(ctx, publish): Promise<TileView> {
      const [labsRuns, loomRuns] = await Promise.all([
        ctx.runsFor(labsSource),
        ctx.runsFor(loomSource),
      ]);
      if (!loomRuns.length) {
        publishOld = publish ?? publishOld;
        started();
        await oldCollection.promise;
      }
      const titles = [...labsRuns, ...loomRuns].map((run) => run.display_title);
      return { status: "good", value: titles.join(", ") };
    },
  };
  const tiles = [
    sourceTile("ci", [labsSource]),
    sourceTile("dau", [loomSource]),
    combined,
  ];
  const messages: string[] = [];
  const read = updateReader();
  let published = (_update: TestUpdate) => {};
  const nextUpdate = () => new Promise<TestUpdate>((resolve) => published = resolve);
  const client = {
    enqueue(value: Uint8Array) {
      const message = dec.decode(value);
      messages.push(message);
      published(read(message));
    },
  } as unknown as ReadableStreamDefaultController<Uint8Array>;
  let refresh: Promise<void> | undefined;
  Date.now = () => now;
  try {
    await tick([fake("github users", () => ({
      status: "good",
      value: "prior combined",
    }))]);
    clients.add(client);
    refresh = tick(tiles, sourceCtx);
    labs.resolve([sourceRun(4, "labs ready")]);
    await oldCollectionStarted;

    now += 60_000;
    await tick(tiles, sourceCtx);
    assertStringIncludes(tileHtml("github users"), "refresh still pending");
    messages.length = 0;

    const loomUpdate = nextUpdate();
    loom.resolve([sourceRun(5, "loom ready")]);
    const first = await loomUpdate;
    assertStringIncludes(tileHtml("dau", first.gridHtml), "loom ready");
    const firstRecent = tileHtml("github users", first.gridHtml);
    assertStringIncludes(firstRecent, "labs ready, loom ready");
    assert(firstRecent.startsWith(`unknown"`));
    assert(!tileHtml("ci", first.gridHtml).includes("labs ready"));
    publishOld({ status: "bad", value: "older cached merge" });
    assertEquals(messages.length, 1);
    assertStringIncludes(tileHtml("github users"), "labs ready, loom ready");

    const labsUpdate = nextUpdate();
    oldCollection.resolve(undefined);
    const second = await labsUpdate;
    assertStringIncludes(tileHtml("ci", second.gridHtml), "labs ready");
    const secondRecent = tileHtml("github users", second.gridHtml);
    assertStringIncludes(secondRecent, "labs ready, loom ready");
    assert(secondRecent.startsWith(`good"`));
    assertEquals(messages.length, 2);
    await refresh;
  } finally {
    clients.delete(client);
    labs.resolve([]);
    loom.resolve([]);
    oldCollection.resolve(undefined);
    try {
      await refresh;
    } finally {
      Date.now = realNow;
    }
  }
});

boardTest("a shared run source preserves each dependent tile's per-source interval", async () => {
  const source = runSource("test/source-cadence", "ci.yml", "main");
  let fetches = 0;
  let fastCollections = 0;
  let slowCollections = 0;
  const sourceCtx: Ctx = {
    runs: () => sourceCtx.runsFor(source),
    runsFor: () => {
      fetches++;
      return Promise.resolve([]);
    },
    env: () => undefined,
  };
  const tiles: Tile[] = [
    {
      label: "ci",
      intervalMs: 0,
      runSources: [source],
      collect(): Promise<TileView> {
        fastCollections++;
        return Promise.resolve({ status: "good" });
      },
    },
    {
      label: "labs ci trust",
      intervalMs: 600_000,
      runSources: [source],
      collect(): Promise<TileView> {
        slowCollections++;
        return Promise.resolve({ status: "good" });
      },
    },
  ];

  await tick(tiles, sourceCtx);
  await tick(tiles, sourceCtx);

  assertEquals(fetches, 2);
  assertEquals(fastCollections, 2);
  assertEquals(slowCollections, 1);
});

// A relay delivery of a run on main of the workflow `file` in `repo`.
function delivered(file: string, repo = "test/delivered"): GitHubDelivery {
  return {
    event: "workflow_run",
    payload: workflowRunPayload(repo, {
      id: 1,
      event: "push",
      head_branch: "main",
      head_sha: "sha-1",
      status: "completed",
      conclusion: "failure",
      run_attempt: 1,
      display_title: "delivered",
      created_at: new Date().toISOString(),
      run_started_at: new Date().toISOString(),
      updated_at: new Date().toISOString(),
      html_url: "",
      head_commit: null,
    }, `.github/workflows/${file}`),
  };
}

boardTest("a relay delivery that changes a run source fetches it at once, and one that does not fetches nothing", async () => {
  const source = runSource("test/delivered", "ci.yml", "main");
  let fetches = 0;
  const sourceCtx: Ctx = {
    runs: () => sourceCtx.runsFor(source),
    runsFor: () => {
      fetches++;
      return Promise.resolve([sourceRun(1, `fetch ${fetches}`)]);
    },
    env: () => undefined,
  };
  const tiles = [{
    ...sourceTile("labs ci trust", [source]),
    intervalMs: 600_000,
  }];
  await tick(tiles, sourceCtx);

  assertEquals(onDelivery(delivered("other.yml"), tiles), false);
  await tick(tiles, sourceCtx);
  assertEquals(fetches, 1);

  using published = observeUpdate(() =>
    tileHtml("labs ci trust").includes("fetch 2")
  );
  assertEquals(onDelivery(delivered("ci.yml"), tiles), true);
  await tick(tiles, sourceCtx);
  await published.promise;
  assertEquals(fetches, 2);
});

boardTest("a relay delivery for a source whose tiles are all being collected fetches it at once, and collects them from it once they are free", async () => {
  const delivered1 = runSource("test/delivered", "ci.yml", "main");
  const other = runSource("test/other", "ci.yml", "main");
  let deliveredFetches = 0;
  const blocked = deferred<void>();
  const release = deferred<void>();
  let blocking = false;
  const sourceCtx: Ctx = {
    runs: () => sourceCtx.runsFor(delivered1),
    runsFor: async (source) => {
      if (source.repo === delivered1.repo) {
        deliveredFetches++;
      } else if (blocking) {
        blocked.resolve();
        await release.promise;
      }
      return [sourceRun(1, source.repo)];
    },
    env: () => undefined,
  };
  const tile = sourceTile("labs ci trust", [delivered1, other]);
  let collections = 0;
  const tiles = [{
    ...tile,
    intervalMs: 600_000,
    collect: (collectionCtx: Ctx) => {
      collections++;
      return tile.collect(collectionCtx);
    },
  }];
  await tick(tiles, sourceCtx);
  blocking = true;
  onDelivery(delivered("ci.yml", other.repo), tiles);
  const busy = tick(tiles, sourceCtx);
  await blocked.promise;

  onDelivery(delivered("ci.yml"), tiles);
  await tick(tiles, sourceCtx);
  assertEquals(deliveredFetches, 2);
  assertEquals(collections, 2);

  // Once free, the tile is collected from the other source's fetch, and then
  // from the delivered source's snapshot it missed.
  using collected = observeUpdate(() => collections === 4);
  release.resolve();
  await busy;
  await collected.promise;
  assertEquals(deliveredFetches, 2);
});

boardTest("a relay delivery during a fetch of its source fetches the source again once that fetch is published", async () => {
  const source = runSource("test/delivered", "ci.yml", "main");
  let fetches = 0;
  const started = deferred<void>();
  const release = deferred<void>();
  const sourceCtx: Ctx = {
    runs: () => sourceCtx.runsFor(source),
    runsFor: async () => {
      const fetch = ++fetches;
      if (fetch === 2) {
        started.resolve();
        await release.promise;
      }
      return [sourceRun(1, `fetch ${fetch}`)];
    },
    env: () => undefined,
  };
  const tiles = [{
    ...sourceTile("labs ci trust", [source]),
    intervalMs: 600_000,
  }];
  await tick(tiles, sourceCtx);
  onDelivery(delivered("ci.yml"), tiles);
  const second = tick(tiles, sourceCtx);
  await started.promise;

  using published = observeUpdate(() =>
    tileHtml("labs ci trust").includes("fetch 3")
  );
  onDelivery(delivered("ci.yml"), tiles);
  await tick(tiles, sourceCtx);
  assertEquals(fetches, 2);
  release.resolve();
  await second;
  await published.promise;
  assertEquals(fetches, 3);
});

boardTest("a failed run source keeps its last good snapshot", async () => {
  const source = runSource("test/stale-source", "ci.yml", "main");
  let failing = false;
  const sourceCtx: Ctx = {
    runs: () => sourceCtx.runsFor(source),
    runsFor: () => failing
      ? Promise.reject(new Error("error sending request for url"))
      : Promise.resolve([sourceRun(3, "last good run")]),
    env: () => undefined,
  };
  const tile = sourceTile("ci", [source]);

  await tick([tile], sourceCtx);
  assertStringIncludes(tileHtml("ci"), "last good run");

  failing = true;
  await tick([tile], sourceCtx);
  const stale = tileHtml("ci");
  assert(stale.startsWith(`unknown"`));
  assertStringIncludes(stale, "last good run");
  assertStringIncludes(stale, "stale-source source unreachable");
});

boardTest("a tile that reports its sources' problems is handed them rather than grayed", async () => {
  const source = runSource("test/reported-source", "ci.yml", "main");
  let failing = false;
  const sourceCtx: Ctx = {
    runs: () => sourceCtx.runsFor(source),
    runsFor: () => failing
      ? Promise.reject(new Error("error sending request for url"))
      : Promise.resolve([sourceRun(3, "last good run")]),
    env: () => undefined,
  };
  const tile: Tile = {
    label: "ci",
    intervalMs: 0,
    runSources: [source],
    reportsSourceProblems: true,
    async collect(ctx): Promise<TileView> {
      const runs = await ctx.runsFor(source);
      const problem = ctx.runSourceProblem?.(source);
      return {
        status: "bad",
        value: `${runs.map((run) => run.display_title).join(", ")} · ${problem ?? "current"}`,
      };
    },
  };

  await tick([tile], sourceCtx);
  assert(tileHtml("ci").startsWith(`bad"`));
  assertStringIncludes(tileHtml("ci"), "last good run · current");

  failing = true;
  await tick([tile], sourceCtx);
  const reported = tileHtml("ci");
  assert(reported.startsWith(`bad"`), reported);
  assertStringIncludes(reported, "last good run · error sending request for url");
});

boardTest("a tile that asks to be collected again is collected from the snapshots it was last published from", async () => {
  const source = runSource("test/collect-again", "ci.yml", "main");
  let fetches = 0;
  const sourceCtx: Ctx = {
    runs: () => sourceCtx.runsFor(source),
    runsFor: () => {
      fetches++;
      return Promise.resolve([sourceRun(3, `fetch ${fetches}`)]);
    },
    env: () => undefined,
  };
  let collections = 0;
  let asked: Ctx | undefined;
  const tile: Tile = {
    label: "ci",
    intervalMs: 60_000,
    runSources: [source],
    async collect(ctx): Promise<TileView> {
      collections++;
      asked ??= ctx;
      const runs = await ctx.runsFor(source);
      return { status: "good", value: `${runs[0].display_title} · ${collections}` };
    },
  };
  // The neighbour is due more often, and its second collection is slow, so a
  // second fetch is held before any tile is published from it.
  const held = deferred<void>();
  const release = deferred<void>();
  let neighbourCollections = 0;
  const neighbour: Tile = {
    label: "labs ci trust",
    intervalMs: 0,
    runSources: [source],
    async collect(ctx): Promise<TileView> {
      if (++neighbourCollections === 2) {
        held.resolve();
        await release.promise;
      }
      const runs = await ctx.runsFor(source);
      return { status: "good", value: runs[0].display_title };
    },
  };

  await tick([tile, neighbour], sourceCtx);
  const second = tick([tile, neighbour], sourceCtx);
  await held.promise;
  // The tile has data of its own to show while that fetch is held.
  using published = observeUpdate(() => tileHtml("ci").includes(" · 2"));
  asked!.collectAgain!();
  await published.promise;
  assertStringIncludes(tileHtml("ci"), "fetch 1 · 2");
  assertStringIncludes(tileHtml("labs ci trust"), "fetch 1");
  release.resolve();
  await second;
  assertEquals(fetches, 2, "the snapshot was not fetched again");
});

boardTest("a tile that reads no run sources is collected again as soon as it asks", async () => {
  const env = (key: string) => key;
  const sourceCtx: Ctx = { runs: () => Promise.resolve([]), runsFor: () => Promise.resolve([]), env };
  let news = "first";
  let collections = 0;
  let asked: Ctx | undefined;
  const tile: Tile = {
    label: "onboarding",
    intervalMs: 60 * 60_000,
    collect(ctx): Promise<TileView> {
      collections++;
      asked = ctx;
      // News that arrives during a collection is shown by one more.
      if (collections === 2) {
        news = "third";
        ctx.collectAgain?.();
        return Promise.resolve({ status: "good", value: "second" });
      }
      return Promise.resolve({ status: "good", value: `${news} ${ctx.env("given")}` });
    },
  };

  await tick([tile], sourceCtx);
  assertStringIncludes(tileHtml("onboarding"), "first given");
  await tick([tile], sourceCtx);
  assertEquals(collections, 1, "the tile is not due");
  using published = observeUpdate(() => tileHtml("onboarding").includes("third given"));
  asked!.collectAgain!();
  await published.promise;
  assertEquals(collections, 3);

  // What it asks for after the board is reset is not collected.
  resetBoardForTest();
  asked!.collectAgain!();
  assertEquals(collections, 3);
});

boardTest("a tile asking to be collected again after the board is reset is not collected", async () => {
  const source = runSource("test/collect-again-reset", "ci.yml", "main");
  const sourceCtx: Ctx = {
    runs: () => sourceCtx.runsFor(source),
    runsFor: () => Promise.resolve([sourceRun(3, "run")]),
    env: () => undefined,
  };
  let collections = 0;
  let asked: Ctx | undefined;
  const tile: Tile = {
    label: "ci",
    intervalMs: 60_000,
    runSources: [source],
    collect(ctx): Promise<TileView> {
      collections++;
      asked ??= ctx;
      return Promise.resolve({ status: "good", value: "collected" });
    },
  };

  await tick([tile], sourceCtx);
  resetBoardForTest();
  // A request left over from before the reset, as a background task of the
  // tile's might make, collects nothing from what the reset cleared.
  const logged: string[] = [];
  const error = console.error;
  console.error = (...args: unknown[]) => logged.push(args.map(String).join(" "));
  try {
    asked!.collectAgain!();
    await Promise.resolve();
  } finally {
    console.error = error;
  }
  assertEquals(collections, 1);
  assertEquals(logged, []);
  // The board can be reset again, so no collection is under way.
  resetBoardForTest();
});

boardTest("a tile asking to be collected again while its snapshot's tiles are being collected waits for their views", async () => {
  const source = runSource("test/collect-again-wait", "ci.yml", "main");
  let fetches = 0;
  const sourceCtx: Ctx = {
    runs: () => sourceCtx.runsFor(source),
    runsFor: () => {
      fetches++;
      return Promise.resolve([sourceRun(3, `fetch ${fetches}`)]);
    },
    env: () => undefined,
  };
  let collections = 0;
  const asked = deferred<void>();
  const tile: Tile = {
    label: "ci",
    intervalMs: 0,
    runSources: [source],
    async collect(ctx): Promise<TileView> {
      const collection = ++collections;
      // In its second collection, the tile has data of its own to show.
      if (collection === 2) {
        ctx.collectAgain?.();
        asked.resolve();
      }
      const runs = await ctx.runsFor(source);
      return { status: "good", value: `${runs[0].display_title} · ${collection}` };
    },
  };
  // The neighbour sharing the snapshot is slow the second time.
  const release = deferred<void>();
  let neighbourCollections = 0;
  const neighbour: Tile = {
    label: "labs ci trust",
    intervalMs: 0,
    runSources: [source],
    async collect(ctx): Promise<TileView> {
      if (++neighbourCollections === 2) await release.promise;
      const runs = await ctx.runsFor(source);
      return { status: "good", value: runs[0].display_title };
    },
  };

  await tick([tile, neighbour], sourceCtx);
  const second = tick([tile, neighbour], sourceCtx);
  await asked.promise;
  assertEquals(collections, 2, "nothing is collected ahead of the neighbour");
  assertStringIncludes(tileHtml("ci"), "fetch 1 · 1");
  using again = observeUpdate(() => tileHtml("ci").includes(" · 3"));
  release.resolve();
  await second;
  await again.promise;
  assertStringIncludes(tileHtml("ci"), "fetch 2 · 3");
  assertStringIncludes(tileHtml("labs ci trust"), "fetch 2");
  assertEquals(fetches, 2);
});

boardTest("a tile still being collected when its source is due stays on the source's schedule", async () => {
  const labs = runSource("test/schedule-labs", "ci.yml", "main");
  const loom = runSource("test/schedule-loom", "ci.yml", "main");
  using time = new FakeTime(Date.now());
  const loomReady = deferred<void>();
  let labsFetches = 0;
  const sourceCtx: Ctx = {
    runs: () => sourceCtx.runsFor(labs),
    runsFor: async (source) => {
      if (source.repo === loom.repo) {
        await loomReady.promise;
        return [sourceRun(3, "loom run")];
      }
      labsFetches++;
      return [sourceRun(3, `labs fetch ${labsFetches}`)];
    },
    env: () => undefined,
  };
  // The tile reads both sources, and its first collection from a loom
  // snapshot is slow.
  const blocked = deferred<void>();
  const release = deferred<void>();
  let slow = true;
  const both: Tile = {
    label: "ci",
    intervalMs: 30_000,
    runSources: [labs, loom],
    async collect(ctx): Promise<TileView> {
      const loomRuns = await ctx.runsFor(loom);
      const labsRuns = await ctx.runsFor(labs);
      if (loomRuns.length && slow) {
        slow = false;
        blocked.resolve();
        await release.promise;
      }
      return { status: "good", value: labsRuns[0]?.display_title ?? "none" };
    },
  };
  const tiles = [
    both,
    { ...sourceTile("labs ci trust", [labs]), intervalMs: 30_000 },
  ];

  const first = tick(tiles, sourceCtx);
  {
    using labsDone = observeUpdate(() =>
      tileHtml("labs ci trust").includes("labs fetch 1")
    );
    await labsDone.promise;
  }
  loomReady.resolve();
  await blocked.promise;

  // The labs source is due while the tile is still being collected from
  // loom, so the trust tile is collected from it without the tile.
  time.tick(30_000);
  await tick(tiles, sourceCtx);
  assertEquals(labsFetches, 2);
  assertStringIncludes(tileHtml("labs ci trust"), "labs fetch 2");
  // Once its slow collection is out, the tile is collected from the snapshot
  // it missed, and shows what the trust tile shows.
  using caughtUp = observeUpdate(() => tileHtml("ci").includes("labs fetch 2"));
  release.resolve();
  await first;
  await caughtUp.promise;

  // The tile counts as collected with that fetch, so nothing fetches labs
  // for it alone, and it shares the next fetch with the trust tile.
  time.tick(15_000);
  await tick(tiles, sourceCtx);
  assertEquals(labsFetches, 2, "labs was not fetched for the tile alone");
  time.tick(15_000);
  await tick(tiles, sourceCtx);
  assertEquals(labsFetches, 3);
});

boardTest("a run source whose fetch fails keeps its last good snapshot until a later fetch succeeds", async () => {
  const source = runSource("test/failing-source", "ci.yml", "main");
  let fetched = () => Promise.resolve([sourceRun(3, "current run")]);
  const sourceCtx: Ctx = {
    runs: () => sourceCtx.runsFor(source),
    runsFor: () => fetched(),
    env: () => undefined,
  };
  const tile = sourceTile("ci", [source]);
  const realError = console.error;
  const errors: string[] = [];
  console.error = (...parts: unknown[]) => errors.push(parts.map(String).join(" "));
  try {
    await tick([tile], sourceCtx);
    assertStringIncludes(tileHtml("ci"), "current run");

    fetched = () => Promise.reject(new Error("GitHub API failed: HTTP 502"));
    await tick([tile], sourceCtx);
    const held = tileHtml("ci");
    assert(held.startsWith(`unknown"`));
    assertStringIncludes(held, "current run");
    assertStringIncludes(held, "failing-source temporarily unavailable");
    assertEquals(errors, [
      "run source test/failing-source ci.yml main failed: GitHub API failed: HTTP 502",
    ]);

    fetched = () => Promise.resolve([sourceRun(2, "newer run")]);
    await tick([tile], sourceCtx);
    const recovered = tileHtml("ci");
    assert(recovered.startsWith(`good"`));
    assertStringIncludes(recovered, "newer run");
    assert(!recovered.includes("unavailable"), recovered);
  } finally {
    console.error = realError;
  }
});

boardTest("a tile can publish cached data while its collection is still running", async () => {
  const messages: string[] = [];
  const client = {
    enqueue(value: Uint8Array) {
      messages.push(dec.decode(value));
    },
  } as unknown as ReadableStreamDefaultController<Uint8Array>;
  let releaseCollection!: (view: TileView) => void;
  const finalView = new Promise<TileView>((resolve) => {
    releaseCollection = resolve;
  });
  let cachedPublished!: () => void;
  const sawCached = new Promise<void>((resolve) => {
    cachedPublished = resolve;
  });
  let publishIntermediate = (_view: TileView) => {};
  let collection: Promise<void> | undefined;
  const read = updateReader();
  clients.add(client);
  try {
    collection = tick([{
      label: "all benchmarks",
      intervalMs: 0,
      async collect(_ctx, publish) {
        publishIntermediate = publish ?? publishIntermediate;
        publish?.({ status: "good", value: "cached" });
        cachedPublished();
        return await finalView;
      },
    }]);
    await sawCached;
    assertEquals(messages.length, 1);
    assertStringIncludes(read(messages[0]).gridHtml, "cached");

    releaseCollection({
      status: "good",
      value: "refreshed",
    });
    await collection;
    assertEquals(messages.length, 2);
    assertStringIncludes(read(messages[1]).gridHtml, "refreshed");
    publishIntermediate({
      status: "bad",
      value: "late cached value",
    });
    assertEquals(messages.length, 2);
    assertStringIncludes(tileHtml("all benchmarks"), "refreshed");
  } finally {
    releaseCollection({
      status: "unknown",
      value: "stopped",
    });
    await collection;
    clients.delete(client);
  }
});

boardTest("a source-backed tile can publish cached data while its collection is still running", async () => {
  const source = runSource("test/intermediate-source", "ci.yml", "main");
  const sourceCtx: Ctx = {
    runs: () => Promise.resolve([]),
    runsFor: () => Promise.resolve([]),
    env: () => undefined,
  };
  const messages: string[] = [];
  const client = {
    enqueue(value: Uint8Array) {
      messages.push(dec.decode(value));
    },
  } as unknown as ReadableStreamDefaultController<Uint8Array>;
  const finalView = deferred<TileView>();
  let cachedPublished = () => {};
  const sawCached = new Promise<void>((resolve) => cachedPublished = resolve);
  let publishIntermediate = (_view: TileView) => {};
  let collection: Promise<void> | undefined;
  const read = updateReader();
  clients.add(client);
  try {
    collection = tick([{
      label: "all benchmarks",
      intervalMs: 0,
      runSources: [source],
      async collect(_ctx, publish) {
        publishIntermediate = publish ?? publishIntermediate;
        publish?.({ status: "good", value: "cached" });
        cachedPublished();
        return await finalView.promise;
      },
    }], sourceCtx);
    await sawCached;
    assertEquals(messages.length, 1);
    assertStringIncludes(read(messages[0]).gridHtml, "cached");

    finalView.resolve({ status: "good", value: "refreshed" });
    await collection;
    assertEquals(messages.length, 2);
    assertStringIncludes(read(messages[1]).gridHtml, "refreshed");
    publishIntermediate({ status: "bad", value: "late cached value" });
    assertEquals(messages.length, 2);
    assertStringIncludes(tileHtml("all benchmarks"), "refreshed");
  } finally {
    finalView.resolve({ status: "unknown", value: "stopped" });
    await collection;
    clients.delete(client);
  }
});

boardTest("sse: /events opens a stream, tick pushes new tile markup, disconnect drops the client", async () => {
  const res = await handle(req("/events"));
  assertEquals(res.headers.get("content-type"), "text/event-stream");
  assertEquals(res.headers.get("cache-control"), "no-cache");
  const reader = res.body!.getReader();
  assertEquals(await chunk(reader), ": connected\n\n");
  assertEquals(clients.size, 1);
  const read = updateReader();
  const initial = read(await chunk(reader));
  // The page reloads itself when these two disagree, so the version the stream
  // reports has to be the one the page it is feeding was built with.
  const page = await (await handle(req("/"))).text();
  assertStringIncludes(
    page,
    `const SHELL_VERSION = ${JSON.stringify(initial.shellVersion)};`,
  );
  assert(initial.ageSeconds >= 0);
  assert(["good", "warn", "bad"].includes(initial.faviconStatus));
  assert(Object.hasOwn(initial, "faviconRedSince"));
  assert(Object.hasOwn(initial, "faviconRedAgeMs"));

  await tick([fake("ci", () => ({ status: "good", value: "live update" }))]);
  const update = read(await chunk(reader));
  assertStringIncludes(tileHtml("ci", update.gridHtml), "live update");
  assert(update.ageSeconds >= 0);
  assertEquals(update.shellVersion, initial.shellVersion);
  assert(["good", "warn", "bad"].includes(update.faviconStatus));
  assert(Object.hasOwn(update, "faviconRedSince"));
  assert(Object.hasOwn(update, "faviconRedAgeMs"));

  await reader.cancel();
  assertEquals(clients.size, 0, "a disconnected browser is not kept as a client");
});

boardTest("sse: a client holding markup is sent the edits to it, and one sent nothing the whole of it", async () => {
  const res = await handle(req("/events"));
  const reader = res.body!.getReader();
  await chunk(reader);
  const read = updateReader();
  read(await chunk(reader));
  const joined: string[] = [];
  const late = {
    enqueue(value: Uint8Array) {
      joined.push(dec.decode(value));
    },
  } as unknown as ReadableStreamDefaultController<Uint8Array>;
  clients.add(late);
  try {
    await tick([fake("ci", () => ({ status: "good", value: "edited" }))]);
    const event = await chunk(reader);
    const sent: DashboardEvent = JSON.parse(event.match(/^data: (.*)$/m)![1]);
    assert(typeof sent.gridHtml !== "string", "a client holding the grid is sent edits");
    const update = read(event);
    assertStringIncludes(tileHtml("ci", update.gridHtml), "edited");

    assertEquals(joined.length, 1);
    const whole = updateReader()(joined[0]);
    assertEquals(whole.gridHtml, update.gridHtml);
  } finally {
    clients.delete(late);
    await reader.cancel();
  }
});

boardTest("message: an edit is saved and sent to every connected dashboard", async () => {
  const events = await handle(req("/events"));
  const reader = events.body!.getReader();
  await chunk(reader);
  const read = updateReader();
  read(await chunk(reader));
  try {
    const response = await handle(new Request("http://localhost/message", {
      method: "PUT",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ text: "  Deploying <main>  " }),
    }));
    assertEquals(response.status, 200);
    const saved = await response.json();
    assertEquals(saved.text, "Deploying <main>");
    assertEquals(typeof saved.updatedAt, "number");
    assertEquals(typeof saved.revision, "number");

    const update = read(await chunk(reader));
    assertEquals(update.message, saved);
    const html = await (await handle(req("/"))).text();
    assertStringIncludes(html, `value="Deploying &lt;main&gt;"`);
  } finally {
    await handle(new Request("http://localhost/message", {
      method: "PUT",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ text: "" }),
    }));
    await reader.cancel();
  }
});

boardTest("message: malformed edits are rejected without changing the message", async () => {
  const malformedJson = await handle(new Request("http://localhost/message", {
    method: "PUT",
    headers: { "content-type": "application/json" },
    body: "{",
  }));
  assertEquals(malformedJson.status, 400);
  assertEquals(await malformedJson.json(), {
    error: "Expected a JSON request body.",
  });

  const missingText = await handle(new Request("http://localhost/message", {
    method: "PUT",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ message: "wrong field" }),
  }));
  assertEquals(missingText.status, 400);

  for (const body of ["null", "42", "[]"]) {
    const response = await handle(new Request("http://localhost/message", {
      method: "PUT",
      headers: { "content-type": "application/json" },
      body,
    }));
    assertEquals(response.status, 400);
  }

  const tooLong = await handle(new Request("http://localhost/message", {
    method: "PUT",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ text: "x".repeat(501) }),
  }));
  assertEquals(tooLong.status, 400);
  assertEquals(await tooLong.json(), {
    error: "Messages are limited to 500 characters.",
  });

  const wrongMethod = await handle(req("/message"));
  assertEquals(wrongMethod.status, 405);
  assertEquals(wrongMethod.headers.get("allow"), "PUT");
});

boardTest("message: a persistence failure returns an error", async () => {
  const temporary = `${dashboardCacheFile("fabric-wall-message.json")}.tmp`;
  await Deno.mkdir(temporary);
  try {
    const response = await handle(new Request("http://localhost/message", {
      method: "PUT",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ text: "Cannot persist" }),
    }));
    assertEquals(response.status, 500);
    assertEquals(await response.json(), {
      error: "Could not save the dashboard message.",
    });
  } finally {
    await Deno.remove(temporary);
  }
});

boardTest("message: a failed expiry write retains the saved text", async () => {
  const realNow = Date.now;
  let now = realNow();
  Date.now = () => now;
  const temporary = `${dashboardCacheFile("fabric-wall-message.json")}.tmp`;
  try {
    const saved = await handle(new Request("http://localhost/message", {
      method: "PUT",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ text: "Still visible" }),
    }));
    assertEquals(saved.status, 200);
    await Deno.mkdir(temporary);
    now += DASHBOARD_MESSAGE_LIFETIME_MS;

    await serveTick(() => {});
    assertStringIncludes(
      await (await handle(req("/"))).text(),
      `value="Still visible"`,
    );
  } finally {
    Date.now = realNow;
    await Deno.remove(temporary);
    await handle(new Request("http://localhost/message", {
      method: "PUT",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ text: "" }),
    }));
  }
});

boardTest("message: the serving clock clears text after its fade completes", async () => {
  const realNow = Date.now;
  let now = realNow();
  Date.now = () => now;
  const events = await handle(req("/events"));
  const reader = events.body!.getReader();
  await chunk(reader);
  const read = updateReader();
  read(await chunk(reader));
  try {
    const saved = await (await handle(new Request("http://localhost/message", {
      method: "PUT",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ text: "Fading announcement" }),
    }))).json();
    assertEquals(read(await chunk(reader)).message.text, "Fading announcement");

    now += DASHBOARD_MESSAGE_LIFETIME_MS;
    await serveTick(() => {});
    assertStringIncludes(await chunk(reader), "event: ping\n");
    assertEquals(read(await chunk(reader)).message, {
      text: "",
      updatedAt: null,
      revision: saved.revision + 1,
    });
  } finally {
    Date.now = realNow;
    await reader.cancel();
  }
});

boardTest("sse: every serving tick sends a heartbeat, so silence means a broken stream", async () => {
  const res = await handle(req("/events"));
  const reader = res.body!.getReader();
  await chunk(reader); // ": connected"
  await chunk(reader); // the snapshot every connection opens with

  let collections = 0;
  await serveTick(() => {
    collections++;
  });
  assertEquals(collections, 1, "the tick still collects what is due");
  const beat = await chunk(reader);
  assertStringIncludes(beat, "event: ping\n");
  // An event with no data is never delivered to the page, so the heartbeat
  // carries its count.
  assertMatch(beat, /^data: \d+$/m);

  await serveTick(() => {});
  const next = await chunk(reader);
  assertStringIncludes(next, "event: ping\n");
  assert(
    Number(next.match(/^data: (\d+)$/m)![1]) >
      Number(beat.match(/^data: (\d+)$/m)![1]),
    "each heartbeat differs from the last",
  );

  await reader.cancel();
});

boardTest("heartbeat: a client whose stream is gone is dropped rather than throwing", async () => {
  const res = await handle(req("/events"));
  const dead = [...clients].at(-1)!;
  await res.body!.cancel();
  clients.add(dead);
  heartbeat();
  assertEquals(clients.size, 0);
});

boardTest("broadcast: a client whose stream is gone is dropped rather than throwing", async () => {
  const res = await handle(req("/events"));
  const dead = [...clients].at(-1)!;
  await res.body!.cancel(); // closes the stream, so enqueueing to it now throws
  clients.add(dead); // back in the set, standing for a disconnect that went unnoticed
  broadcast({
    gridHtml: "",
    ageSeconds: 0,
    shellVersion: "test-shell",
    faviconStatus: "good",
    faviconRedSince: null,
    faviconRedAgeMs: null,
    message: { text: "", updatedAt: null, revision: 0 },
  });
  assertEquals(clients.size, 0);
});

boardTest("sse: a serving tick sends an open live page its new markup, and only live pages have a stream", async () => {
  const refused = await handle(req(`/events?page=${encodeURIComponent("/not-a-route")}`));
  assertEquals(refused.status, 404);
  await refused.body?.cancel();

  // The test selection page reads a manifest store holding what `published`
  // holds, on a clock the test moves.
  const published: Record<string, string> = {};
  const realFetch = globalThis.fetch;
  const realNow = Date.now;
  let now = realNow();
  Date.now = () => now;
  globalThis.fetch = (input) => {
    const url = new URL(input instanceof Request ? input.url : String(input));
    return Promise.resolve(
      url.pathname.endsWith("/o")
        ? Response.json({ items: Object.keys(published).map((name) => ({ name })) })
        : new Response(Object.values(published)[0]),
    );
  };
  try {
    const res = await handle(req(`/events?page=${encodeURIComponent("/labs/test-selection")}`));
    assertEquals(res.headers.get("content-type"), "text/event-stream");
    const reader = res.body!.getReader();
    assertEquals(await chunk(reader), ": connected\n\n");
    const opened = await chunk(reader);
    assertStringIncludes(opened, "event: page\n");
    assertStringIncludes(opened, "No selection manifest has been published yet.");
    assertEquals(clients.size, 0, "a page's stream is not the dashboard's");

    const manifest = sampleManifest({ generatedAt: "2026-09-25T20:00:00.000Z" });
    published[`${selectionPrefix(LABS_DATASET)}manifest-${manifest.generatedAt}-x.json.gz`] =
      JSON.stringify(manifest);
    now += MANIFEST_SHARE_MS + 1;
    await serveTick(() => {});
    assertStringIncludes(await chunk(reader), "event: ping\n");
    const updated = await chunk(reader);
    assertStringIncludes(updated, "event: page\n");
    assertStringIncludes(updated, "generated 2026-09-25 20:00 UTC");
    await reader.cancel();
  } finally {
    globalThis.fetch = realFetch;
    Date.now = realNow;
  }
});

boardTest("sse: the CI jobs page is live", async () => {
  const res = await handle(req(`/events?page=${encodeURIComponent("/ci")}`));
  assertEquals(res.headers.get("content-type"), "text/event-stream");
  const reader = res.body!.getReader();
  assertEquals(await chunk(reader), ": connected\n\n");
  const opened = await chunk(reader);
  assertStringIncludes(opened, "event: page\n");
  assertStringIncludes(opened, "has not finished a collection yet");
  await reader.cancel();
});

boardTest("sse: a repository's page is live and follows the tiles' views as they are published", async () => {
  const res = await handle(
    req(`/events?page=${encodeURIComponent("/repos?name=labs")}`),
  );
  assertEquals(res.headers.get("content-type"), "text/event-stream");
  const reader = res.body!.getReader();
  assertEquals(await chunk(reader), ": connected\n\n");
  const opened = await chunk(reader);
  assertStringIncludes(opened, "event: page\n");
  assertStringIncludes(opened, "labs ci trust");
  assertStringIncludes(opened, "not collected yet");
  assertStringIncludes(opened, "The runs have not been read yet.");

  // The page hears of a view as it is published, without waiting for a
  // serving tick.
  await tick([fake("labs ci trust", () => ({ status: "good", value: "97.5%" }))]);
  const updated = await chunk(reader);
  assertStringIncludes(updated, "event: page\n");
  assertStringIncludes(updated, "97.5%");
  await reader.cancel();
});

boardTest("sse: the page of a tile shown on its own is live and follows the tile's views as they are published", async () => {
  const res = await handle(req(`/events?page=${encodeURIComponent("/commits")}`));
  assertEquals(res.headers.get("content-type"), "text/event-stream");
  const reader = res.body!.getReader();
  assertEquals(await chunk(reader), ": connected\n\n");
  const opened = await chunk(reader);
  assertStringIncludes(opened, "event: page\n");
  assertStringIncludes(opened, `class=\\"tile unknown\\" data-tile-label=\\"recent commits\\"`);

  await tick([fake("recent commits", () => ({ status: "good", value: "landed" }))]);
  const updated = await chunk(reader);
  assertStringIncludes(updated, "event: page\n");
  assertStringIncludes(updated, "landed");
  await reader.cancel();
});

boardTest("a tile on a page of its own that finishes a pass last settles the favicon's recovery", async () => {
  await tick([fake("ci", () => ({ status: "bad", value: "failing" }))]);
  assert(faviconRedSinceInPage() !== "null", "a red dashboard starts its red streak");

  const commits = deferred<TileView>();
  using ciPublished = observeUpdate(() => tileHtml("ci").includes("passing"));
  const pass = tick([
    fake("ci", () => ({ status: "good", value: "passing" })),
    fake("recent commits", () => commits.promise),
  ]);
  await ciPublished.promise;
  assert(
    faviconRedSinceInPage() !== "null",
    "the streak stands while the pass is still collecting",
  );

  commits.resolve({ status: "good", value: "landed" });
  await pass;
  assertEquals(faviconRedSinceInPage(), "null", "the settled pass ends the streak");
});

boardTest("the dashboard's freshness counts only the tiles it shows", async () => {
  const sent: string[] = [];
  const client = {
    enqueue(value: Uint8Array) {
      sent.push(dec.decode(value));
    },
  } as unknown as ReadableStreamDefaultController<Uint8Array>;
  clients.add(client);
  try {
    await tick([fake("recent commits", () => ({ status: "good", value: "landed" }))]);
    assertEquals(sent, [], "a tile on a page of its own sends the dashboard nothing");
    assertEquals((await (await handle(req("/healthz"))).json()).at, 0);

    await tick([fake("ci", () => ({ status: "good", value: "passing" }))]);
    assertEquals(sent.length, 1, "a tile on the dashboard sends it an update");
    assert((await (await handle(req("/healthz"))).json()).at > 0);
  } finally {
    clients.delete(client);
  }
});

boardTest("routes: a tile's drill-down path wins over the page; anything else is the page", async () => {
  const gantt = await handle(req("/bench?view=gantt&repo=cfs"));
  assertEquals(gantt.status, 200);
  assertEquals(gantt.headers.get(VERSION_HEADER), SERVING_VERSION);
  assertEquals(gantt.headers.get("content-type"), "text/html; charset=utf-8");
  const html = await gantt.text();
  assertStringIncludes(html, "<title>CI run Gantt</title>");
  assertStringIncludes(html, `${CFS_REPO} · ${CFS_CI_WORKFLOW}`);

  const sha = "c".repeat(40);
  const commitGantt = await handle(
    req(`/ci-gantt?repo=labs&sha=${sha}&limit=1&mainOnly=1&run=901:1`),
  );
  assertEquals(commitGantt.status, 200);
  assertStringIncludes(
    await commitGantt.text(),
    `<title>CI Gantt · ${sha.slice(0, 7)}</title>`,
  );

  const repos = await handle(req("/repos"));
  assertEquals(repos.status, 200);
  assertStringIncludes(await repos.text(), "<title>Repositories</title>");

  const fallback = await handle(req("/not-a-route"));
  assertEquals(fallback.status, 200);
  assertEquals(fallback.headers.get("content-type"), "text/html; charset=utf-8");
  assertStringIncludes(await fallback.text(), "<title>Dashboard — LIVE</title>");

  // A change sent where no route takes it is refused, rather than answered
  // with the board as though it had been made.
  const unrouted = await handle(
    new Request("http://localhost/test-selection/flaky/fixes", {
      method: "PUT",
      body: "{}",
    }),
  );
  assertEquals(unrouted.status, 404);
  await unrouted.body?.cancel();
  const routed = await handle(
    new Request("http://localhost/labs/test-selection/flaky/fixes", {
      method: "PUT",
      body: "{}",
    }),
  );
  assertEquals(routed.status, 400);
  await routed.body?.cancel();
});

boardTest("routes: /runners is the runners page, marked with the serving version", async () => {
  const res = await handle(req("/runners"));
  assertEquals(res.status, 200);
  assertEquals(res.headers.get(VERSION_HEADER), SERVING_VERSION);
  assertEquals(res.headers.get("content-type"), "text/html; charset=utf-8");
  assertStringIncludes(await res.text(), "<title>Runners</title>");
});

boardTest("routes: /runners/socket without a WebSocket upgrade is a 426", async () => {
  const res = await handle(req("/runners/socket"));
  assertEquals(res.status, 426);
  await res.body?.cancel();
});

boardTest("routes: /runners/key serves the runners socket's key, never cached", async () => {
  const res = await handle(req("/runners/key"));
  assertEquals(res.status, 200);
  assertEquals(res.headers.get("cache-control"), "no-store");
  assertEquals(res.headers.get("content-type"), "text/plain; charset=utf-8");
  const key = await res.text();
  assert(key.length > 0, "the key is not empty");
  assertEquals(await (await handle(req("/runners/key"))).text(), key);
});

boardTest("routes: /runners/changed accepts a POST, and refuses any other method, or a page's POST, with a 405 or 403", async () => {
  const posted = await handle(new Request("http://localhost/runners/changed", { method: "POST" }));
  assertEquals(posted.status, 202);
  await posted.body?.cancel();

  const read = await handle(req("/runners/changed"));
  assertEquals(read.status, 405);
  assertEquals(read.headers.get("allow"), "POST");
  await read.body?.cancel();

  const fromPage = await handle(
    new Request("http://localhost/runners/changed", { method: "POST", headers: { origin: "https://example.com" } }),
  );
  assertEquals(fromPage.status, 403);
  await fromPage.body?.cancel();
});

boardTest("routes: a /runners/socket upgrade without the served key is a 403", async () => {
  const key = await (await handle(req("/runners/key"))).text();
  for (const query of ["", `?key=${encodeURIComponent(`${key}x`)}`]) {
    const res = await handle(
      new Request(`http://localhost/runners/socket${query}`, {
        headers: { upgrade: "websocket" },
      }),
    );
    assertEquals(res.status, 403, query);
    await res.body?.cancel();
  }
});

boardTest("start: serves the handler on the configured port and keeps collecting", () => {
  const served: { opts: Deno.ServeTcpOptions; handler: unknown }[] = [];
  const logged: string[] = [];
  let collections = 0;
  const log = console.log;
  console.log = (m: string) => logged.push(m);
  let timer: ReturnType<typeof setInterval> | undefined;
  try {
    timer = start(((opts: Deno.ServeTcpOptions, handler: unknown) => {
      served.push({ opts, handler });
      opts.onListen?.({ transport: "tcp", hostname: "localhost", port: PORT });
      return undefined;
    }) as unknown as typeof Deno.serve, () => {
      collections++;
    }, new GitHubWebhooks(), new RunnerController()).timer;
  } finally {
    clearInterval(timer);
    console.log = log;
  }
  assertEquals(served.length, 1);
  assertEquals(served[0].opts.port, PORT);
  assertEquals(served[0].handler, handle, "every request goes through the one handler");
  assertStringIncludes(logged[0], `http://localhost:${PORT}`);
  assertStringIncludes(logged[0], `${TILES.length} tiles registered`);
  assertEquals(collections, 1, "startup collects immediately");
});

boardTest("start: the work it schedules on its clock both heartbeats and collects", async () => {
  const res = await handle(req("/events"));
  const reader = res.body!.getReader();
  await chunk(reader); // ": connected"
  await chunk(reader); // the snapshot every connection opens with

  const log = console.log;
  console.log = () => {};
  let collections = 0;
  let timer: ReturnType<typeof setInterval> | undefined;
  let onTick = () => Promise.resolve();
  try {
    ({ timer, onTick } = start(
      ((opts: Deno.ServeTcpOptions) => {
        opts.onListen?.({ transport: "tcp", hostname: "localhost", port: PORT });
        return undefined;
      }) as unknown as typeof Deno.serve,
      () => {
        collections++;
      },
      new GitHubWebhooks(),
      new RunnerController(),
    ));
  } finally {
    clearInterval(timer);
    console.log = log;
  }
  assertEquals(collections, 1, "the startup collection does not go through the clock");

  // Without this, a browser hears nothing between tile changes and replaces a
  // healthy stream once a minute forever.
  await onTick();
  assertStringIncludes(await chunk(reader), "event: ping\n");
  assertEquals(collections, 2);

  await reader.cancel();
});

boardTest("start: collects through its collector when a relay delivery changes a run source, and not otherwise", async () => {
  const log = console.log;
  console.log = () => {};
  const relay = new FakeRelay();
  let collections = 0;
  const collected = deferred<void>();
  let timer: ReturnType<typeof setInterval> | undefined;
  try {
    ({ timer } = start(
      ((opts: Deno.ServeTcpOptions) => {
        opts.onListen?.({ transport: "tcp", hostname: "localhost", port: PORT });
        return undefined;
      }) as unknown as typeof Deno.serve,
      () => {
        if (++collections === 2) collected.resolve();
      },
      relay.webhooks,
      new RunnerController(),
    ));
  } finally {
    clearInterval(timer);
    console.log = log;
  }
  await relay.open();
  await relay.deliver("issues", {});
  const run = {
    id: 1,
    event: "push",
    head_branch: "main",
    head_sha: "sha-1",
    status: "completed",
    conclusion: "failure",
    run_attempt: 1,
    display_title: "delivered",
    created_at: new Date().toISOString(),
    run_started_at: new Date().toISOString(),
    updated_at: new Date().toISOString(),
    html_url: "",
    head_commit: null,
  };
  await relay.deliver(
    "workflow_run",
    workflowRunPayload(REPO, run, `.github/workflows/${CI_WORKFLOW}`),
  );
  await collected.promise;
  assertEquals(collections, 2);
});

boardTest("start: connects to the relay, and connects again on its clock once the connection ends", async () => {
  const log = console.log;
  console.log = () => {};
  const relay = new FakeRelay();
  let timer: ReturnType<typeof setInterval> | undefined;
  let onTick = () => Promise.resolve();
  try {
    ({ timer, onTick } = start(
      ((opts: Deno.ServeTcpOptions) => {
        opts.onListen?.({ transport: "tcp", hostname: "localhost", port: PORT });
        return undefined;
      }) as unknown as typeof Deno.serve,
      () => {},
      relay.webhooks,
      new RunnerController(),
    ));
  } finally {
    clearInterval(timer);
    console.log = log;
  }
  assertEquals(relay.connections, 1);
  await onTick();
  assertEquals(relay.connections, 1, "an open connection is kept");

  await relay.end();
  await onTick();
  assertEquals(relay.connections, 2);
});

boardTest("start: binds the runners page's feed to the relay it is given", async () => {
  const key = async () => await (await handle(req("/runners/key"))).text();
  const before = await key();
  const log = console.log;
  console.log = () => {};
  const relay = new FakeRelay();
  let timer: ReturnType<typeof setInterval> | undefined;
  try {
    ({ timer } = start(
      ((opts: Deno.ServeTcpOptions) => {
        opts.onListen?.({ transport: "tcp", hostname: "localhost", port: PORT });
        return undefined;
      }) as unknown as typeof Deno.serve,
      () => {},
      relay.webhooks,
      new RunnerController(),
    ));
  } finally {
    clearInterval(timer);
    console.log = log;
  }

  const after = await key();
  assert(after !== before, "a feed of its own serves a key of its own");
  assertEquals(await key(), after);
});

boardTest("start: connects to the controller, and connects again on its clock once the connection ends", async () => {
  const log = console.log;
  console.log = () => {};
  const fake = new FakeController();
  let timer: ReturnType<typeof setInterval> | undefined;
  let onTick = () => Promise.resolve();
  try {
    ({ timer, onTick } = start(
      ((opts: Deno.ServeTcpOptions) => {
        opts.onListen?.({ transport: "tcp", hostname: "localhost", port: PORT });
        return undefined;
      }) as unknown as typeof Deno.serve,
      () => {},
      new GitHubWebhooks(),
      fake.controller,
    ));
  } finally {
    clearInterval(timer);
    console.log = log;
  }
  assertEquals(fake.connections, 1);
  await onTick();
  assertEquals(fake.connections, 1, "an open connection is kept");

  await fake.end();
  await onTick();
  assertEquals(fake.connections, 2);
});

// Runs `deno run` in this package as the Dockerfile does, but with no network
// access, so serving fails where it would bind the port. The child reads a
// copy of the checked-in lock it may not change, and skips V8's code cache,
// which would report a module's top-level branches as run whether they ran or
// not. `program` is the module `-` reads from standard input.
async function runWithoutNetwork(
  module: string,
  program = "",
): Promise<{ success: boolean; stderr: string }> {
  const directory = await Deno.makeTempDir({ prefix: "dashboard-server-run-" });
  try {
    const lock = join(directory, "deno.lock");
    await Deno.copyFile(fromFileUrl(new URL("../deno.lock", import.meta.url)), lock);
    const child = new Deno.Command(Deno.execPath(), {
      args: ["run", `--lock=${lock}`, "--frozen", "--no-code-cache", "--allow-env", module],
      cwd: fromFileUrl(new URL(".", import.meta.url)),
      env: { DASHBOARD_PORT: "18731", NO_COLOR: "1" },
      stdin: "piped",
      stdout: "null",
      stderr: "piped",
    }).spawn();
    const stdin = child.stdin.getWriter();
    await stdin.write(new TextEncoder().encode(program));
    await stdin.close();
    const { success, stderr } = await child.output();
    return { success, stderr: new TextDecoder().decode(stderr) };
  } finally {
    await Deno.remove(directory, { recursive: true });
  }
}

test("running the file serves on DASHBOARD_PORT before it reaches any source", async () => {
  const { success, stderr } = await runWithoutNetwork("server.ts");
  assert(!success, stderr);
  assertStringIncludes(stderr, 'Requires net access to "0.0.0.0:18731"');
  assertEquals(stderr.split("Requires net access").length, 2, stderr);
});

test("importing the file serves nothing", async () => {
  const { success, stderr } = await runWithoutNetwork("-", 'await import("./server.ts");');
  assert(success, stderr);
  assert(!stderr.includes("Requires net access"), stderr);
});

describe("workflow activity", () => {
  beforeEach(resetBoardForTest);
  afterEach(resetBoardForTest);

  it("preserves the last badge while measurements keep refreshing", async () => {
    using time = new FakeTime(Date.now() + 86_400_000);
    let value = "50%";
    let reads = 0;
    let activity = Promise.resolve<boolean | undefined>(true);
    const tiles: Tile[] = ["labs selection", "labs flakes"].map((label) => ({
      label,
      intervalMs: 30_000,
      collectActivity: () => activity,
      collect: () => {
        reads++;
        return Promise.resolve({
          status: "good",
          value,
          extra: "<span>chart</span>",
        });
      },
    }));
    await tick(tiles);
    for (const tile of tiles) {
      expect(tileHtml(tile.label)).toContain('class="running"');
    }
    const pending = deferred<boolean | undefined>();
    activity = pending.promise;
    time.tick(30_001);
    value = "75%";
    using published = observeUpdate(() =>
      tiles.every((tile) => tileHtml(tile.label).includes("75%"))
    );
    const collecting = tick(tiles);
    try {
      await published.promise;
      time.tick(60_001);
      value = "100%";
      await tick(tiles);
      expect(reads).toBe(6);
      for (const tile of tiles) {
        const html = tileHtml(tile.label);
        assert(html.startsWith('good"'));
        expect(html).toContain("100%");
        expect(html).toContain("chart");
        expect(html).toContain('class="running"');
        assert(!html.includes("refresh still pending"));
      }
    } finally {
      pending.resolve(false);
      await collecting;
    }
    for (const tile of tiles) {
      assert(!tileHtml(tile.label).includes('class="running"'));
    }
  });

  it("publishes activity changes while measurements remain pending", async () => {
    using _time = new FakeTime(Date.now() + 2 * 86_400_000);
    const oldView: TileView = {
      status: "good",
      value: "50%",
    };
    let measurement = Promise.resolve(oldView);
    let running = false;
    const tile: Tile = {
      label: "labs selection",
      intervalMs: 0,
      collectActivity: () => Promise.resolve(running),
      collect: () => measurement,
    };
    await tick([tile]);
    const pending = deferred<TileView>();
    measurement = pending.promise;
    running = true;
    using published = observeUpdate(() =>
      tileHtml(tile.label).includes('class="running"')
    );
    const collecting = tick([tile]);
    try {
      await published.promise;
      expect(tileHtml(tile.label)).toContain("50%");
      running = false;
      await tick([tile]);
      assert(!tileHtml(tile.label).includes('class="running"'));
      expect(tileHtml(tile.label)).toContain("50%");
    } finally {
      pending.resolve({ ...oldView, value: "75%" });
      await collecting;
    }
    expect(tileHtml(tile.label)).toContain("75%");
  });

  it("preserves measurements and other header facets when activity reads fail", async () => {
    using _time = new FakeTime(Date.now() + 3 * 86_400_000);
    const view: TileView = {
      status: "warn",
      value: "2 flaky tests",
      aside:
        '<span class="hfacet" title="24h old">24h old</span><span>history warning</span>',
      extra: "<span>chart</span>",
    };
    const tile: Tile = {
      label: "labs flakes",
      intervalMs: 0,
      collect: () => Promise.resolve(view),
      collectActivity: () => Promise.reject(new Error('bad "<script>"')),
    };
    await tick([tile]);
    const html = tileHtml(tile.label);
    assert(html.startsWith('warn"'));
    for (
      const content of [
        "2 flaky tests",
        "chart",
        "24h old",
        "history warning",
        "activity unknown",
        "temporarily unavailable",
      ]
    ) {
      expect(html).toContain(content);
    }
    assert(!html.includes('bad "<script>"'));
    tile.collectActivity = () => Promise.resolve(undefined);
    await tick([tile]);
    assert(!tileHtml(tile.label).includes("activity unknown"));
    expect(tileHtml(tile.label)).toContain("history warning");
  });
});
