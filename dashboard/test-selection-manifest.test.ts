import {
  assertEquals,
  assertExists,
  assertRejects,
  assertStringIncludes,
  assertThrows,
} from "@std/assert";
import {
  type Manifest,
  MANIFEST_SCHEMA_VERSION,
  sampleEntry,
  sampleManifest,
} from "@commonfabric/test-support/records";
import { test } from "@commonfabric/test-support/test";

import {
  corpusSeconds,
  FLAKE_WINDOW_FALLBACK_DAYS,
  LANE_BUDGET_FALLBACK_SECONDS,
  laneBudgetOf,
  ManifestSchemaError,
  newestManifest,
  selectedCount,
  selectedSeconds,
  selectedShare,
  shareLabel,
  selectionPrefix,
} from "./test-selection-manifest.ts";
import { manifestPrefix } from "@commonfabric/ci/selection/store";
import type { TestSelectionSource } from "./test-selection-history.ts";
import { makeTestFlakes } from "./tiles/test-flakes.ts";
import { makeTestSelection } from "./tiles/test-selection.ts";
import { HEALTH_SECTION_ID, testSelectionPath } from "./test-selection-page.ts";
import type { Ctx } from "./types.ts";
import { LABS_DATASET } from "./config.ts";
import { FlakyFixes } from "./flaky-fixes.ts";

const PREFIX = selectionPrefix(LABS_DATASET).replace(/\/$/, "");

/**
 * A store answering one listing and the objects it named. Bodies are the
 * text a real fetch delivers: the store serves with transcoding, so the
 * gzip an object is stored under is already decoded by the time a reader
 * sees it.
 */
function storeOf(objects: Record<string, string>): typeof fetch {
  return ((input: string | URL | Request) => {
    const url = new URL(String(input instanceof Request ? input.url : input));
    if (url.pathname.endsWith("/o")) {
      const items = Object.keys(objects).map((name) => ({ name }));
      return Promise.resolve(new Response(JSON.stringify({ items }), { status: 200 }));
    }
    const name = decodeURIComponent(url.pathname.split("/").slice(2).join("/"));
    const body = objects[name];
    return Promise.resolve(
      body === undefined
        ? new Response("", { status: 404 })
        : new Response(body as BodyInit, { status: 200 }),
    );
  }) as typeof fetch;
}

test("newestManifest takes the newest object under the prefix", async () => {
  const older = sampleManifest({ generatedAt: "2026-08-20T00:00:00.000Z" });
  const newer = sampleManifest({ generatedAt: "2026-08-20T04:00:00.000Z" });
  const found = await newestManifest(LABS_DATASET, storeOf({
      [`${PREFIX}/manifest-2026-08-20T00:00:00.000Z-a.json.gz`]:
        JSON.stringify(older),
      [`${PREFIX}/manifest-2026-08-20T04:00:00.000Z-b.json.gz`]:
        JSON.stringify(newer),
    }));
  assertEquals(found?.generatedAt, "2026-08-20T04:00:00.000Z");
});

test("newestManifest reports a body that is not a manifest", async () => {
  await assertRejects(
    () =>
      newestManifest(LABS_DATASET, storeOf({
          [`${PREFIX}/manifest-2026-08-20T04:00:00.000Z-b.json.gz`]:
            "{not a manifest",
        })),
    Error,
    "not a manifest",
  );
});

test("newestManifest reports a body that fails part way as what stopped it", async () => {
  const listed = storeOf({
    [`${PREFIX}/manifest-2026-08-20T04:00:00.000Z-b.json.gz`]: "",
  });
  await assertRejects(
    () =>
      newestManifest(LABS_DATASET, async (input, init) => {
        const response = await listed(input, init);
        const listing = String(input).includes("prefix=");
        return listing ? response : new Response(ReadableStream.from(
          (function* () {
            yield new TextEncoder().encode('{"schema":');
            throw new TypeError("the connection was lost");
          })(),
        ));
      }),
    TypeError,
    "the connection was lost",
  );
});

test("newestManifest reports a manifest whose lane names a test outside its corpus", async () => {
  const stray = JSON.stringify({ k: "unit", s: "x", n: "y" });
  const manifest = sampleManifest({
    lanes: [{
      lane: 1,
      projectedSeconds: 1,
      batches: [{ suite: "memory", identities: [stray] }],
    }],
  });
  const name = `${PREFIX}/manifest-2026-08-20T04:00:00.000Z-b.json.gz`;
  await assertRejects(
    () =>
      newestManifest(LABS_DATASET, storeOf({ [name]: JSON.stringify(manifest) })),
    Error,
    `manifest ${name}: lane 1 names ${stray}, which the corpus lacks`,
  );
});

test("the reader looks where the publisher writes", () => {
  // Two spellings of the area would part company the first time either
  // moved, and what that produces is a reader listing objects that are
  // all refused: a fault where a figure should be.
  assertEquals(
    `${manifestPrefix(LABS_DATASET.store)}/`,
    selectionPrefix(LABS_DATASET),
  );
});

test("a version ahead is named even where its shape dropped a field", async () => {
  // A later shape may drop a field this reader requires, as the
  // calibration has already lost one. Deciding from the body's declared
  // version holds there; offering the body under this reader's own
  // version does not, because the validator then refuses it over the
  // missing field and the version goes unreported.
  const name = `${PREFIX}/manifest-2026-08-20T04:00:00.000Z-a.json.gz`;
  const ahead = MANIFEST_SCHEMA_VERSION + 1;
  const error = await assertRejects(
    () =>
      newestManifest(LABS_DATASET, storeOf({
          [name]: JSON.stringify({
            ...sampleManifest({}),
            schema: ahead,
            calibration: { setupCost: {}, suites: {} },
          }),
        })),
    ManifestSchemaError,
  );
  assertStringIncludes(error.reason, `schema ${ahead}`);
});

test("a broken body of a shape this reader does read is a plain fault", async () => {
  // The reader reads earlier shapes, so an earlier one it cannot parse is
  // a broken object rather than one from further ahead. Naming its shape
  // would say the dashboard cannot read that shape, which is false, and would
  // have the dashboard stop fetching an object it should read again.
  const name = `${PREFIX}/manifest-2026-08-20T04:00:00.000Z-a.json.gz`;
  const error = await assertRejects(
    () =>
      newestManifest(LABS_DATASET, storeOf({
          [name]: JSON.stringify({
            ...sampleManifest({}),
            schema: MANIFEST_SCHEMA_VERSION - 1,
            entries: "not a list of entries",
          }),
        })),
    Error,
    "not a manifest",
  );
  assertEquals(error instanceof ManifestSchemaError, false);
});

test("a broken body of this reader's own version is a plain fault", async () => {
  const name = `${PREFIX}/manifest-2026-08-20T04:00:00.000Z-a.json.gz`;
  const error = await assertRejects(
    () =>
      newestManifest(LABS_DATASET, storeOf({
          [name]: JSON.stringify({
            ...sampleManifest({}),
            entries: "not a list of entries",
          }),
        })),
    Error,
    "not a manifest",
  );
  assertEquals(error instanceof ManifestSchemaError, false);
});

test("newestManifest names a version it cannot read", async () => {
  const name = `${PREFIX}/manifest-2026-08-20T04:00:00.000Z-a.json.gz`;
  const later = MANIFEST_SCHEMA_VERSION + 1;
  const error = await assertRejects(
    () =>
      newestManifest(LABS_DATASET, storeOf({
          [name]: JSON.stringify({
            ...sampleManifest({}),
            schema: later,
          }),
        })),
    ManifestSchemaError,
  );
  assertStringIncludes(error.message, name);
  assertEquals(
    error.reason,
    `store holds schema ${later}, this dashboard reads ${MANIFEST_SCHEMA_VERSION}`,
  );
});

test("a tile and the page name a schema rather than saying nothing useful", async () => {
  const error = new ManifestSchemaError("a.json.gz", 1);
  const source: TestSelectionSource = {
    latest: () => Promise.reject(error),
    history: () => Promise.resolve({ samples: [], errors: [] }),
  };
  for (
    const tile of [
      makeTestFlakes(LABS_DATASET, { fixes: new FlakyFixes(LABS_DATASET), source }),
      makeTestSelection(LABS_DATASET, { fixes: new FlakyFixes(LABS_DATASET), source }),
    ]
  ) {
    const view = await tile.collect(CTX);
    assertEquals(view.value, "—");
    assertEquals(view.sub, error.reason);
  }
  const route = makeTestSelection(LABS_DATASET, { fixes: new FlakyFixes(LABS_DATASET), source }).routes?.find((r) =>
    r.path === testSelectionPath(LABS_DATASET)
  );
  assertExists(route);
  const url = new URL(`http://dashboard${testSelectionPath(LABS_DATASET)}`);
  const body = await (await route.handler(new Request(url), url)).text();
  assertStringIncludes(body, error.reason);
  assertEquals(body.includes("temporarily unavailable"), false);
});

test("a body that is not an object declares no version", async () => {
  // A body is untrusted input, and JSON has values that are not objects.
  // Neither of these declares a version, and asking one whether it owns a
  // field is a question only an object answers.
  const name = `${PREFIX}/manifest-2026-08-20T04:00:00.000Z-a.json.gz`;
  for (const body of ["null", "42", '"a string"']) {
    const error = await assertRejects(
      () => newestManifest(LABS_DATASET, storeOf({ [name]: body })),
      Error,
      "not a manifest",
    );
    assertEquals(error instanceof ManifestSchemaError, false);
  }
});

test("a version inherited from the prototype is not a declared one", async () => {
  // A body declares a version in its own field or not at all. Reading an
  // inherited one would refuse an object that is no manifest at all, and
  // refuse it for the life of the process.
  const name = `${PREFIX}/manifest-2026-08-20T04:00:00.000Z-a.json.gz`;
  // deno-lint-ignore no-explicit-any
  (Object.prototype as any).schema = MANIFEST_SCHEMA_VERSION + 1;
  try {
    const error = await assertRejects(
      () =>
        newestManifest(LABS_DATASET, storeOf({ [name]: JSON.stringify({ not: "a manifest" }) })),
      Error,
      "not a manifest",
    );
    assertEquals(error instanceof ManifestSchemaError, false);
  } finally {
    // deno-lint-ignore no-explicit-any
    delete (Object.prototype as any).schema;
  }
});

test("newestManifest reports nothing when the store holds none", async () => {
  assertEquals(await newestManifest(LABS_DATASET, storeOf({})), undefined);
});

/**
 * A store that lists one manifest and then answers for the object
 * itself however the caller says. The listing has to succeed for the
 * reader to reach the object at all.
 */
function storeRefusing(answer: () => Promise<Response>): typeof fetch {
  const name = `${PREFIX}/manifest-2026-08-20T04:00:00.000Z-a.json.gz`;
  return ((input: string | URL | Request) => {
    const url = new URL(String(input instanceof Request ? input.url : input));
    if (url.pathname.endsWith("/o")) {
      return Promise.resolve(
        new Response(JSON.stringify({ items: [{ name }] }), { status: 200 }),
      );
    }
    return answer();
  }) as typeof fetch;
}

test("newestManifest reports a refused manifest", async () => {
  // Listed but not readable, which is what a manifest deleted between
  // the listing and the read looks like.
  for (const status of [403, 404, 500]) {
    await assertRejects(
      () =>
        newestManifest(LABS_DATASET, storeRefusing(() =>
            Promise.resolve(new Response("", { status }))
          )),
      Error,
      `HTTP ${status}`,
    );
  }
});

test("newestManifest reports a failed read", async () => {
  await assertRejects(
    () =>
      newestManifest(LABS_DATASET, storeRefusing(() => Promise.reject(new Error("no network")))),
    Error,
    "no network",
  );
});

test("newestManifest reports an unreachable store", async () => {
  await assertRejects(
    () =>
      newestManifest(LABS_DATASET, (() =>
          Promise.reject(new Error("no network"))) as typeof fetch),
    Error,
    "no network",
  );
});

const CTX: Ctx = {
  runs: () => Promise.resolve([]),
  runsFor: () => Promise.resolve([]),
  env: () => undefined,
};

/** A reader over a store holding one manifest under a fixed name. */
function reading(
  manifest: Manifest,
): TestSelectionSource {
  const fetchImpl = storeOf({
    [`${PREFIX}/manifest-2026-08-20T04:00:00.000Z-a.json.gz`]:
      JSON.stringify(manifest),
  });
  return {
    latest: () => newestManifest(LABS_DATASET, fetchImpl),
    history: () => Promise.resolve({ samples: [], errors: [] }),
  };
}

test("both test tiles are unknown when there is no manifest", async () => {
  const empty: TestSelectionSource = {
    latest: () => Promise.resolve(undefined),
    history: () => Promise.resolve({ samples: [], errors: [] }),
  };
  for (
    const tile of [
      makeTestFlakes(LABS_DATASET, { fixes: new FlakyFixes(LABS_DATASET), source: empty }),
      makeTestSelection(LABS_DATASET, { fixes: new FlakyFixes(LABS_DATASET), source: empty }),
    ]
  ) {
    const view = await tile.collect(CTX);
    assertEquals(view.status, "unknown");
    assertEquals(view.sub, "no selection manifest yet");
  }
});

test("the flake tile is green when nothing is withheld as flaky", async () => {
  const tile = makeTestFlakes(LABS_DATASET, { fixes: new FlakyFixes(LABS_DATASET),
    source: reading(sampleManifest()),
    now: () => Date.parse("2026-08-20T00:30:00.000Z"),
  });
  const view = await tile.collect(CTX);
  assertEquals(view.status, "good");
  assertEquals(view.value, "no flaky tests");
  // What the conclusion was drawn from: the window the share is measured
  // over, and how long ago the publisher measured it.
  assertEquals(view.sub, `${FLAKE_WINDOW_FALLBACK_DAYS} days of runs · 30m old`);
});

test("the flake tile counts what selection held back, and points at them", async () => {
  const longName = "space > flakes with a name that keeps going past the tile limit";
  const noisy = sampleEntry({ k: "unit", s: "memory", n: longName, v: "worker" }, {
    flakeRate: 0.4,
  });
  const manifest = sampleManifest({
    entries: [noisy],
    withheld: [{ test: noisy.test, suite: noisy.suite, reason: "flaky" }],
  });
  const view = await makeTestFlakes(LABS_DATASET, { fixes: new FlakyFixes(LABS_DATASET),
    source: reading(manifest),
    now: () => Date.parse("2026-08-20T04:00:00.000Z"),
  }).collect(CTX);
  assertEquals(view.status, "warn");
  assertEquals(view.value, "1 flaky test");
  assertEquals(view.sub, `${FLAKE_WINDOW_FALLBACK_DAYS} days of runs · 4h old`);
  // A source with no history adds no chart or test names to the tile.
  assertEquals(view.extra, undefined);
  assertEquals(view.href, "/labs/test-selection#flaky");
  assertEquals(view.hint, "flakes ↗ · as JSON at /labs/test-selection/flaky.json");
});

test("the selection tile says what share of the corpus's tests and test time would run", async () => {
  // One test of two, and a quarter of the time.
  const entry = sampleEntry({ k: "unit", s: "memory", n: "a" }, { cost: 1800 });
  const other = sampleEntry({ k: "unit", s: "memory", n: "b" }, { cost: 5400 });
  const manifest = sampleManifest({
    entries: [entry, other],
    lanes: [{
      lane: 1,
      projectedSeconds: 3,
      batches: [{
        suite: entry.suite,
        identities: [JSON.stringify(entry.test)],
      }],
    }],
  });
  const view = await makeTestSelection(LABS_DATASET, { fixes: new FlakyFixes(LABS_DATASET),
    source: reading(manifest),
    now: () => Date.parse("2026-08-20T05:00:00.000Z"),
  }).collect(CTX);
  assertEquals(view.status, "good");
  assertEquals(view.value, "50%<small> tests · </small>25%<small> time</small>");
  assertEquals(view.valueLabel, "50% of tests, 25% of test time");
  assertEquals(view.sub, "1 of 2 · 30m of 2h");
  assertEquals(view.href, "/labs/test-selection");
  assertEquals(view.hint, "lanes ↗");
});

test("the selected time counts each identity a lane names at its own cost", () => {
  const a = sampleEntry({ k: "unit", s: "memory", n: "a" }, { cost: 2 });
  const b = sampleEntry({ k: "unit", s: "memory", n: "b" }, { cost: 3 });
  const c = sampleEntry({ k: "unit", s: "memory", n: "c" }, { cost: 5 });
  const lanes = (...identities: string[][]) =>
    identities.map((names, index) => ({
      lane: index + 1,
      projectedSeconds: 10,
      batches: [{ suite: a.suite, identities: names }],
    }));
  const manifest = sampleManifest({
    entries: [a, b, c],
    lanes: lanes([JSON.stringify(a.test)], [JSON.stringify(c.test)]),
  });
  assertEquals(corpusSeconds(manifest), 10);
  assertEquals(selectedSeconds(manifest), 7);
  assertEquals(selectedCount(manifest), 2);
  assertEquals(selectedShare(7, 10), 70);

  const stray = JSON.stringify({ k: "unit", s: "x", n: "y" });
  assertThrows(
    () =>
      selectedSeconds(
        sampleManifest({ entries: [a], lanes: lanes([], [stray]) }),
      ),
    Error,
    `lane 2 names ${stray}, which the corpus lacks`,
  );
});

test("a share under ten percent keeps a decimal place", () => {
  assertEquals(shareLabel(294, 10_000), "2.9%");
  assertEquals(shareLabel(0, 1), "0.0%");
  assertEquals(shareLabel(996, 10_000), "10%");
  assertEquals(shareLabel(254, 1_000), "25%");
  assertEquals(shareLabel(0, 0), "—");
});

test("the selection tile counts a test measured at no cost", async () => {
  const free = sampleEntry({ k: "unit", s: "memory", n: "a" }, { cost: 0 });
  const other = sampleEntry({ k: "unit", s: "memory", n: "b" }, { cost: 0 });
  const manifest = sampleManifest({
    entries: [free, other],
    lanes: [{
      lane: 1,
      projectedSeconds: 0,
      batches: [{ suite: free.suite, identities: [JSON.stringify(free.test)] }],
    }],
  });
  const view = await makeTestSelection(LABS_DATASET, { fixes: new FlakyFixes(LABS_DATASET),
    source: reading(manifest),
    now: () => Date.parse("2026-08-20T05:00:00.000Z"),
  }).collect(CTX);
  assertEquals(view.status, "good");
  // With no test time to take a share of, the share of time is a dash.
  assertEquals(view.value, "50%<small> tests · </small>—<small> time</small>");
  assertEquals(view.sub, "1 of 2 · 0m of 0m");
});

test("the selection tile is unknown for a manifest with no tests", async () => {
  const view = await makeTestSelection(LABS_DATASET, { fixes: new FlakyFixes(LABS_DATASET),
    source: reading(sampleManifest({ entries: [] })),
    now: () => Date.parse("2026-08-20T05:00:00.000Z"),
  }).collect(CTX);
  assertEquals(view.status, "unknown");
  assertEquals(view.value, "—");
  assertEquals(view.sub, "selection manifest has no tests");
});

test("the selection tile goes amber once the manifest has gone stale", async () => {
  const view = await makeTestSelection(LABS_DATASET, { fixes: new FlakyFixes(LABS_DATASET),
    source: reading(sampleManifest()),
    now: () => Date.parse("2026-08-21T04:00:00.000Z"),
  }).collect(CTX);
  assertEquals(view.status, "warn");
  assertEquals(view.aside, '<span class="hfacet" title="28h old">28h old</span>');
  // Staleness reports itself in the badge, so it leaves the sub line to
  // the counts of tests and test time rather than taking it.
  assertEquals(view.sub, "0 of 1 · 0m of 0m");
});

test("the lane budget comes from the manifest that named it", () => {
  assertEquals(laneBudgetOf({ LANE_BUDGET_SECONDS: 180 }), 180);
  assertEquals(laneBudgetOf({}), LANE_BUDGET_FALLBACK_SECONDS);
  assertEquals(laneBudgetOf({ LANE_BUDGET_SECONDS: 0 }), LANE_BUDGET_FALLBACK_SECONDS);
  assertEquals(laneBudgetOf({ LANE_BUDGET_SECONDS: "x" }), LANE_BUDGET_FALLBACK_SECONDS);
});

test("the selection tile goes red when a lane is past its budget", async () => {
  const heavy = sampleEntry({ k: "unit", s: "memory", n: "a" }, { cost: 400 });
  const manifest = sampleManifest({
    entries: [heavy],
    lanes: [{
      lane: 1,
      projectedSeconds: 400,
      batches: [{
        suite: heavy.suite,
        identities: [JSON.stringify(heavy.test)],
      }],
    }],
  });
  const view = await makeTestSelection(LABS_DATASET, { fixes: new FlakyFixes(LABS_DATASET),
    source: reading(manifest),
    now: () => Date.parse("2026-08-20T05:00:00.000Z"),
  }).collect(CTX);
  assertEquals(view.status, "bad");
  // The overrun is why the tile is red, so it takes the line the share holds.
  assertEquals(
    view.sub,
    `fullest lane 400s of ${LANE_BUDGET_FALLBACK_SECONDS}s`,
  );
});

test("the selection tile goes amber while a test is too long for any lane", async () => {
  const huge = sampleEntry({ k: "integration", s: "cli", n: "acl.sh" }, { cost: 900 });
  const other = sampleEntry({ k: "unit", s: "memory", n: "b" }, { cost: 1 });
  const manifest = sampleManifest({
    entries: [huge, other],
    unschedulable: [{ test: huge.test, suite: huge.suite, cost: 900 }],
    lanes: [{
      lane: 1,
      projectedSeconds: 1,
      batches: [{ suite: other.suite, identities: [JSON.stringify(other.test)] }],
    }],
  });
  const view = await makeTestSelection(LABS_DATASET, { fixes: new FlakyFixes(LABS_DATASET),
    source: reading(manifest),
    now: () => Date.parse("2026-08-20T05:00:00.000Z"),
  }).collect(CTX);
  assertEquals(view.status, "warn");
  // The share is still the headline; what the tile turned amber for takes
  // the line under it.
  assertEquals(view.value, "50%<small> tests · </small>0.1%<small> time</small>");
  assertEquals(view.sub, "1 test too long for any lane");
  assertEquals(view.href, testSelectionPath(LABS_DATASET));
  assertEquals(view.hint, "lanes ↗");
});

test("the selection tile counts every test no lane can hold", async () => {
  const heavy = (n: string) =>
    sampleEntry({ k: "integration", s: "cli", n }, { cost: 900 });
  const manifest = sampleManifest({
    entries: [heavy("a"), heavy("b")],
    unschedulable: [
      { test: heavy("a").test, suite: "cli", cost: 900 },
      { test: heavy("b").test, suite: "cli", cost: 900 },
    ],
  });
  const view = await makeTestSelection(LABS_DATASET, { fixes: new FlakyFixes(LABS_DATASET),
    source: reading(manifest),
    now: () => Date.parse("2026-08-20T05:00:00.000Z"),
  }).collect(CTX);
  assertEquals(view.status, "warn");
  assertEquals(view.sub, "2 tests too long for any lane");
});

test("a lane past its budget outranks the tests no lane can hold", async () => {
  const heavy = sampleEntry({ k: "unit", s: "memory", n: "a" }, { cost: 400 });
  const huge = sampleEntry({ k: "integration", s: "cli", n: "acl.sh" }, { cost: 900 });
  const manifest = sampleManifest({
    entries: [heavy, huge],
    unschedulable: [{ test: huge.test, suite: huge.suite, cost: 900 }],
    lanes: [{
      lane: 1,
      projectedSeconds: 400,
      batches: [{ suite: heavy.suite, identities: [JSON.stringify(heavy.test)] }],
    }],
  });
  const view = await makeTestSelection(LABS_DATASET, { fixes: new FlakyFixes(LABS_DATASET),
    source: reading(manifest),
    now: () => Date.parse("2026-08-20T05:00:00.000Z"),
  }).collect(CTX);
  assertEquals(view.status, "bad");
  assertEquals(view.sub, `fullest lane 400s of ${LANE_BUDGET_FALLBACK_SECONDS}s`);
});

test("the selection tile goes red when the publisher found the cost model broken", async () => {
  const heavy = sampleEntry({ k: "unit", s: "memory", n: "a" }, { cost: 400 });
  const manifest = sampleManifest({
    entries: [heavy],
    lanes: [{
      lane: 1,
      projectedSeconds: 400,
      batches: [{ suite: heavy.suite, identities: [JSON.stringify(heavy.test)] }],
    }],
    health: {
      suites: { "pattern-unit": { fixed: 351, tooLong: 181, batches: 0 } },
      lanes: { observed: 0, pastBound: 0, projectedInside: 0, overran: 0 },
      alarms: ["pattern-unit: a lane pays 5m51s before it runs any of it"],
    },
  });
  const view = await makeTestSelection(LABS_DATASET, { fixes: new FlakyFixes(LABS_DATASET),
    source: reading(manifest),
    now: () => Date.parse("2026-08-20T05:00:00.000Z"),
  }).collect(CTX);
  assertEquals(view.status, "bad");
  // Ahead of the overrun, which a broken model is the likelier cause of.
  assertEquals(view.sub, "cost model broken: 1 alarm");
  assertEquals(view.href, `${testSelectionPath(LABS_DATASET)}#${HEALTH_SECTION_ID}`);
});

test("the selection tile stays green for a cost model that holds", async () => {
  const view = await makeTestSelection(LABS_DATASET, { fixes: new FlakyFixes(LABS_DATASET),
    source: reading(sampleManifest({
      health: {
        suites: {},
        lanes: { observed: 0, pastBound: 0, projectedInside: 0, overran: 0 },
        alarms: [],
      },
    })),
    now: () => Date.parse("2026-08-20T05:00:00.000Z"),
  }).collect(CTX);
  assertEquals(view.status, "good");
  assertEquals(view.href, testSelectionPath(LABS_DATASET));
});

test("the selection tile serves the page both tiles link to", async () => {
  const tile = makeTestSelection(LABS_DATASET, { fixes: new FlakyFixes(LABS_DATASET), source: reading(sampleManifest()) });
  const route = tile.routes?.find((r) => r.path === testSelectionPath(LABS_DATASET));
  assertExists(route);
  const url = new URL(`http://dashboard${testSelectionPath(LABS_DATASET)}`);
  const response = await route.handler(new Request(url), url);
  assertEquals(
    response.headers.get("content-type"),
    "text/html; charset=utf-8",
  );
  assertStringIncludes(await response.text(), "<title>labs test selection</title>");
});

test("both tiles link into the page the route serves", async () => {
  const source = reading(sampleManifest());
  const flakes = await makeTestFlakes(LABS_DATASET, { fixes: new FlakyFixes(LABS_DATASET), source }).collect(CTX);
  const selection = await makeTestSelection(LABS_DATASET, { fixes: new FlakyFixes(LABS_DATASET), source }).collect(CTX);
  assertEquals(selection.href, testSelectionPath(LABS_DATASET));
  assertEquals(flakes.href?.split("#")[0], testSelectionPath(LABS_DATASET));
});

test("a tile lets a store failure through, for the dashboard to gray it", async () => {
  // The dashboard turns a collection that throws into a gray tile carrying the
  // reason, which is what separates an unreadable store from an empty one.
  const failing: TestSelectionSource = {
    latest: () => Promise.reject(new Error("no network")),
    history: () => Promise.reject(new Error("no network")),
  };
  for (
    const tile of [
      makeTestFlakes(LABS_DATASET, { fixes: new FlakyFixes(LABS_DATASET), source: failing }),
      makeTestSelection(LABS_DATASET, { fixes: new FlakyFixes(LABS_DATASET), source: failing }),
    ]
  ) {
    await assertRejects(() => tile.collect(CTX), Error, "no network");
  }
});

test("the page says a store could not be read, rather than that it is empty", async () => {
  const tile = makeTestSelection(LABS_DATASET, { fixes: new FlakyFixes(LABS_DATASET),
    source: {
      latest: () => Promise.reject(new Error("no network")),
      history: () => Promise.reject(new Error("no network")),
    },
  });
  const route = tile.routes?.find((r) => r.path === testSelectionPath(LABS_DATASET));
  assertExists(route);
  const url = new URL(`http://dashboard${testSelectionPath(LABS_DATASET)}`);
  const response = await route.handler(new Request(url), url);
  assertEquals(response.status, 503);
  const body = await response.text();
  assertStringIncludes(body, "could not be read: source unreachable");
  assertEquals(body.includes("has been published yet"), false);
});
