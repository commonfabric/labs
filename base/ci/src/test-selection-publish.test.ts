import { expect } from "@std/expect";
import { join } from "@std/path";

import {
  checkoutCommit,
  CHUNK,
  create,
  dayPartitions,
  inputChoice,
  livePrevious,
  liveStore,
  main,
  namingSurfaces,
  parseArgs,
  type PublishDeps,
  SHARD_CHUNK,
  type StoreAccess,
  throughClient,
} from "./test-selection-publish.ts";
import {
  AliasResolver,
  buildObjectBody,
  coverageRecords,
  gunzipToText,
  objectUrl,
  parseJsonStream,
  parseManifest,
  RECORD_SCHEMA_VERSION,
  type RunContext,
  serializeRecordLine,
  testIdentityKey,
  type TestRecord,
} from "@commonfabric/test-support/records";
import { describe, it } from "@commonfabric/test-support/test";
import {
  emptyAggregate,
  Fold,
  parseAggregate,
  partitionOf,
} from "./test-selection/build.ts";
import {
  emptyState,
  type IdentityState,
  NEW_REAL_TEST_FAILURE_RULE,
} from "./test-selection/score.ts";
import {
  manifestPrefix,
  stateObjectName,
  statePrefix,
} from "./test-selection/store.ts";
import { coverageGateSuite } from "./test-topology/coverage-gates.ts";
import { MANIFEST_SCHEMA_VERSION } from "./test-selection/manifest.ts";
import { deriveDials } from "./test-selection/policy.ts";
import {
  batchMeasurementName,
  hooksMeasurementName,
  laneMeasurementName,
} from "./lane-measurement.ts";
import {
  reportFromText,
  repositoryCommittedAt,
  sampleManifest,
  TEST_DIALS,
  testRepository,
} from "./test-selection/testing.ts";
import { ObservationSpool } from "./test-selection/observation-spool.ts";
import { rollupManifestName, rollupPrefix } from "./test-records-compact.ts";
import { ciSubmissionsPrefix, type RecordStore } from "./record-store.ts";
import type { Suite } from "./test-topology/suite.ts";
import type { CoverageMember } from "./repository.ts";

/**
 * A topology holding the one suite these cases record against. Supplied
 * rather than read from the tree: what the publisher does with a
 * classified identity is the subject, and walking the repository for
 * every case would make each of them depend on what the tree holds.
 */
const TOPOLOGY: Suite[] = [{
  id: "workspace-unit",
  recordSurfaces: [{ kind: "unit", scope: "memory" }],
  needs: ["deno"],
  units: ["runtime/memory/test/space.test.ts"],
  unavailable: [],
  whole: [],
  locate: (record) =>
    record.test.k === "unit" && record.test.s === "memory"
      ? { level: "unit", unit: "runtime/memory/test/space.test.ts" }
      : undefined,
  command: () => Promise.resolve([]),
}];

const suites = () => Promise.resolve(TOPOLOGY);

/** The coverage member the measured topologies declare a set over. */
const MEMORY: CoverageMember = {
  name: "runtime/memory",
  scope: "memory",
  sources: ["runtime/memory"],
};

/**
 * The repository the publisher publishes for, but where a case says
 * otherwise: its one coverage member is the one the measured topologies
 * declare a set over, and it leaves no member out of the gate.
 */
const BAKERY = testRepository({
  topology: suites,
  coverage: {
    ...testRepository().coverage,
    members: () => Promise.resolve([MEMORY]),
  },
});

/** Where `BAKERY`'s records and manifests live. */
const STORE = BAKERY.store;

/**
 * No previous manifest, and so no coverage baselines carried from one.
 * Reading a real one reads the store, which is not a question a test of
 * the fold should reach the network to answer.
 */
const noPrevious = () => Promise.resolve(undefined);

/**
 * The publisher, checked out at a fixed commit and joining no renamed
 * test to its history unless a case says otherwise, so that no case asks
 * git or the tree the tests run in about either.
 */
const publish = (args: readonly string[], deps: PublishDeps) =>
  main(args, {
    checkout: () => Promise.resolve("c".repeat(40)),
    aliases: () => Promise.resolve(new AliasResolver([])),
    ...deps,
  });

/** The one unit that topology holds. */
const UNIT = "runtime/memory/test/space.test.ts";

/**
 * A topology whose one suite places a record by the file it carries, the
 * way a suite whose units are files does. A record with no file reaches
 * no unit, which is what leaves an identity unplaced in practice.
 */
const needsFile = () =>
  Promise.resolve<Suite[]>([{
    ...TOPOLOGY[0]!,
    locate: (record) =>
      record.file === UNIT ? { level: "unit", unit: UNIT } : undefined,
  }]);

/**
 * A topology whose two suites both claim what the records carry, which
 * is the defect the drift guard fails on: nothing in a record says which
 * of them owns it.
 */
const twoSuites = () =>
  Promise.resolve<Suite[]>([
    TOPOLOGY[0]!,
    { ...TOPOLOGY[0]!, id: "runner-unit" },
  ]);

/** Everything a call said on one console stream, as one string. */
async function saying(
  call: () => Promise<unknown>,
  stream: "log" | "warn" | "error" = "log",
): Promise<string> {
  const lines: string[] = [];
  const said = console[stream];
  console[stream] = (line: string) => lines.push(line);
  try {
    await call();
  } finally {
    console[stream] = said;
  }
  return lines.join("\n");
}

/** The manifest a run created. */
async function publishedManifest(created: Map<string, Uint8Array>) {
  const name = [...created.keys()].find((one) => one.includes("/manifest-"))!;
  return parseManifest(await gunzipToText(created.get(name)!))!;
}

/**
 * A topology whose suite has lost the unit the records name, the way it
 * looks once a test file is deleted or moved.
 */
const lostUnit = () =>
  Promise.resolve<Suite[]>([{
    ...TOPOLOGY[0]!,
    units: [],
    locate: () => undefined,
  }]);

/** The newest manifest a run created. */
async function newestPublished(created: Map<string, Uint8Array>) {
  const newest = [...created.keys()].filter((one) => one.includes("/manifest-"))
    .sort().at(-1)!;
  return parseManifest(await gunzipToText(created.get(newest)!))!;
}

/** The identities the newest manifest a run created holds. */
async function newestManifest(
  created: Map<string, Uint8Array>,
): Promise<string[]> {
  const newest = [...created.keys()].filter((name) =>
    name.includes("/manifest-")
  ).sort().at(-1)!;
  const manifest = parseManifest(await gunzipToText(created.get(newest)!))!;
  return manifest.entries.map((entry) => entry.test.n).sort();
}

const CI = (day: string, run: string) =>
  `bakery/test-records/submissions/ci/v1/${day}/run-${run}-a.ndjson`;
const LOCAL = (day: string, who: string) =>
  `bakery/test-records/submissions/local/${who}/v1/${day}/01K3-branch.ndjson`;

describe("test-selection-publish", () => {
  describe("parseArgs()", () => {
    it("defaults to the incremental path", () => {
      const options = parseArgs([], TEST_DIALS);
      expect(options?.bootstrap).toBe(false);
      expect(options?.dryRun).toBe(false);
    });

    it("widens the window for a bootstrap", () => {
      expect(parseArgs(["--bootstrap"], TEST_DIALS)?.days).toBe(
        Math.max(TEST_DIALS.CHURN_WINDOW_DAYS, TEST_DIALS.FLAKE_WINDOW_DAYS),
      );
    });

    it("reads a bootstrap's window back as far as the longest window", () => {
      const longer = TEST_DIALS.FLAKE_WINDOW_DAYS + 30;
      const dials = deriveDials({ ...TEST_DIALS, CHURN_WINDOW_DAYS: longer });
      expect(parseArgs(["--bootstrap"], dials)?.days).toBe(longer);
      expect(parseArgs([], dials)?.days).not.toBe(longer);
    });

    it("lets an asked-for window win, whichever order it was typed", () => {
      expect(parseArgs(["--days", "3", "--bootstrap"], TEST_DIALS)?.days).toBe(
        3,
      );
      expect(parseArgs(["--bootstrap", "--days", "3"], TEST_DIALS)?.days).toBe(
        3,
      );
    });

    it("takes a window, an output directory, and a concurrency", () => {
      const options = parseArgs([
        "--days",
        "3",
        "--out",
        "/tmp/out",
        "--concurrency",
        "8",
      ], TEST_DIALS);
      expect(options?.days).toBe(3);
      expect(options?.out).toBe("/tmp/out");
      expect(options?.concurrency).toBe(8);
    });

    it("returns undefined for anything it does not understand", () => {
      expect(parseArgs(["--nonsense"], TEST_DIALS)).toBeUndefined();
      expect(parseArgs(["--days", "0"], TEST_DIALS)).toBeUndefined();
      expect(parseArgs(["--days"], TEST_DIALS)).toBeUndefined();
      expect(parseArgs(["--concurrency", "x"], TEST_DIALS)).toBeUndefined();
      expect(parseArgs(["--out"], TEST_DIALS)).toBeUndefined();
      expect(parseArgs(["--create"], TEST_DIALS)).toBeUndefined();
    });

    it("takes a directory to create from, and nothing beside it", () => {
      expect(parseArgs(["--create", "/tmp/out"], TEST_DIALS)?.create).toBe(
        "/tmp/out",
      );
      expect(parseArgs(["--create", "/tmp/out", "--bootstrap"], TEST_DIALS))
        .toBeUndefined();
      expect(parseArgs(["--dry-run", "--create", "/tmp/out"], TEST_DIALS))
        .toBeUndefined();
    });
  });

  describe("namingSurfaces()", () => {
    const key = (kind: string, scope: string, name: string, variant?: string) =>
      JSON.stringify(
        variant === undefined
          ? [kind, scope, name]
          : [kind, scope, name, variant],
      );

    it("names the worst first, with its own count", () => {
      expect(namingSurfaces([
        key("unit", "utils", "a"),
        key("unit", "llm", "b"),
        key("unit", "utils", "c"),
      ])).toBe("2 surface(s): unit:utils 2, unit:llm 1");
    });

    it("separates a variant from the surface it varies", () => {
      // The two run in different configurations and are fixed in
      // different places, so they are not one surface.
      expect(namingSurfaces([
        key("integration", "patterns", "a"),
        key("integration", "patterns", "b", "server-execution"),
      ])).toBe(
        "2 surface(s): integration:patterns 1, " +
          "integration:patterns:server-execution 1",
      );
    });

    it("counts the surfaces it does not name", () => {
      const keys = ["a", "b", "c", "d", "e", "f", "g"].map((scope) =>
        key("unit", scope, "one")
      );
      expect(namingSurfaces(keys)).toContain("7 surface(s): ");
      expect(namingSurfaces(keys)).toContain(", and 2 more");
    });

    it("passes over a key that names no identity", () => {
      expect(namingSurfaces(["not an identity key", key("unit", "utils", "a")]))
        .toBe("1 surface(s): unit:utils 1");
    });
  });

  describe("dayPartitions()", () => {
    it("lists the window oldest first", () => {
      expect(dayPartitions(new Date("2026-08-20T04:00:00Z"), 3)).toEqual([
        "2026/08/18",
        "2026/08/19",
        "2026/08/20",
      ]);
    });

    it("lists one day for a window of one", () => {
      expect(dayPartitions(new Date("2026-08-20T04:00:00Z"), 1)).toEqual([
        "2026/08/20",
      ]);
    });
  });

  describe("checkoutCommit()", () => {
    it("returns the commit the checkout's branch names", async () => {
      const root = await repositoryCommittedAt("2026-08-20T00:00:00Z");
      try {
        const head = await Deno.readTextFile(join(root, ".git", "HEAD"));
        const branch = head.trim().replace(/^ref: /, "");
        const commit = await Deno.readTextFile(join(root, ".git", branch));
        expect(await checkoutCommit(root)).toBe(commit.trim());
      } finally {
        await Deno.remove(root, { recursive: true });
      }
    });

    it("throws where the checked-out branch has no commit yet", async () => {
      const root = await repositoryCommittedAt("2026-08-20T00:00:00Z");
      try {
        await Deno.writeTextFile(
          join(root, ".git", "HEAD"),
          "ref: refs/heads/unborn\n",
        );
        await expect(checkoutCommit(root)).rejects.toThrow(
          "reading the checked-out commit failed",
        );
      } finally {
        await Deno.remove(root, { recursive: true });
      }
    });
  });

  describe("partitionOf()", () => {
    it("reads the day out of either area's names", () => {
      expect(partitionOf(CI("2026/08/20", "1"))).toBe("2026/08/20");
      expect(partitionOf(LOCAL("2026/08/20", "ianh"))).toBe("2026/08/20");
    });

    it("reads nothing out of a name that carries no day", () => {
      expect(partitionOf("bakery/test-selection/v1/state/x.json.gz")).toBe("");
    });
  });

  describe("inputChoice()", () => {
    it("passes over a pair whose receipt says its rollup is folded", () => {
      // Rollups of this format carry no record of which arrivals they
      // cover, so nothing can say how much a raw object would repeat.
      expect(
        inputChoice({ settled: true, foldedRaw: false, rollup: true }),
      ).toBe("settled");
      expect(
        inputChoice({ settled: true, foldedRaw: true, rollup: true }),
      ).toBe("settled");
    });

    it("takes the rollup of a pair nothing has been folded from", () => {
      expect(
        inputChoice({ settled: false, foldedRaw: false, rollup: true }),
      ).toBe("rollup");
    });

    it("keeps a pair with raw contributions on the raw path", () => {
      // A rollup written afterwards would overlap them.
      expect(
        inputChoice({ settled: false, foldedRaw: true, rollup: true }),
      ).toBe("raw");
    });

    it("reads raw where there is no rollup, which is every local source", () => {
      expect(
        inputChoice({ settled: false, foldedRaw: false, rollup: false }),
      ).toBe("raw");
    });
  });

  describe("throughClient()", () => {
    it("sends a request as it was asked, through the client it was given", async () => {
      const server = Deno.serve(
        { hostname: "127.0.0.1", port: 0, onListen() {} },
        (request) => new Response(request.headers.get("x-asked") ?? "none"),
      );
      const client = Deno.createHttpClient({ http1: true, http2: false });
      try {
        const fetchImpl = throughClient(client);
        const response = await fetchImpl(
          `http://127.0.0.1:${server.addr.port}/`,
          { headers: { "x-asked": "yes" } },
        );
        expect(await response.text()).toBe("yes");
        client.close();
        await expect(
          fetchImpl(`http://127.0.0.1:${server.addr.port}/`),
        ).rejects.toThrow();
      } finally {
        await server.shutdown();
      }
    });
  });

  describe("liveStore()", () => {
    /**
     * A store whose every request is answered by `answer`, recording each
     * request it was asked.
     */
    function answering(
      answer: (request: Request) => Response | Promise<Response>,
      token: () => string | undefined = () => "a token",
    ) {
      const requests: Request[] = [];
      const fetchImpl = (
        input: string | URL | Request,
        init?: RequestInit,
      ): Promise<Response> => {
        const request = new Request(input, init);
        requests.push(request);
        return Promise.resolve(answer(request));
      };
      return {
        store: liveStore({ ...STORE, bucket: "bucket" }, fetchImpl, token),
        requests,
      };
    }

    it("asks Cloud Storage to decode an aggregate before Deno reads it", async () => {
      const { store, requests } = answering(() =>
        new Response('{"complete":true}')
      );

      expect(await parseJsonStream(await store.readBytes("state.json.gz")))
        .toEqual({ complete: true });
      expect(requests.length).toBe(1);
      expect(requests[0]!.headers.get("accept-encoding")).toBe("identity");
    });

    it("lists the names under a prefix through the fetch it is given", async () => {
      const { store, requests } = answering(() =>
        Response.json({ items: [{ name: "a/1" }, { name: "a/2" }] })
      );
      expect(await store.list("a/")).toEqual(["a/1", "a/2"]);
      expect(new URL(requests[0]!.url).searchParams.get("prefix")).toBe("a/");
    });

    it("reads a stored report through the fetch it is given", async () => {
      const body = object("c1", "pass", "2026-08-20T01:00:00.000Z");
      const { store, requests } = answering(() => new Response(body));
      const report = await store.read("a/1");
      expect(report.objectName).toBe("a/1");
      expect(report.records.map((record) => record.outcome)).toEqual(["pass"]);
      expect(requests[0]!.url).toBe(objectUrl("bucket", "a/1"));
    });

    it("throws where the store will not give the bytes of an object", async () => {
      const { store } = answering(() =>
        new Response("missing", { status: 404 })
      );
      await expect(store.readBytes("state.json.gz")).rejects.toThrow(
        "HTTP 404",
      );
    });

    it("creates an object with the credential it is given", async () => {
      const { store, requests } = answering(() => new Response("{}"));
      await store.create("selection/v1/m.json.gz", new Uint8Array([1, 2]));
      expect(requests.map((request) => request.method)).toEqual(["POST"]);
      expect(requests[0]!.headers.get("authorization")).toBe(
        "Bearer a token",
      );
      expect(await requests[0]!.text()).toContain(
        '"name":"selection/v1/m.json.gz"',
      );
    });

    it("creates nothing, and throws, without a credential", async () => {
      const { store, requests } = answering(
        () => new Response("{}"),
        () => undefined,
      );
      expect(store.token()).toBeUndefined();
      await expect(store.create("m.json.gz", new Uint8Array([1])))
        .rejects.toThrow("no write credential");
      expect(requests).toEqual([]);
    });

    it("names a day's rollup shards from its rollup manifest", async () => {
      const shard = "0000-of-0001.ndjson";
      const { store, requests } = answering(() =>
        Response.json({
          schema: RECORD_SCHEMA_VERSION,
          day: DAY,
          shards: [shard],
        })
      );
      expect(await store.rollupShards(DAY)).toEqual([
        `${rollupPrefix(DAY, STORE.records)}${shard}`,
      ]);
      expect(requests[0]!.url).toBe(
        objectUrl("bucket", rollupManifestName(DAY, STORE.records)),
      );
    });

    it("reads a day whose rollup manifest cannot be reached as a day with no rollup", async () => {
      const { store } = answering(() => {
        throw new TypeError("network unreachable");
      });
      expect(await store.rollupShards(DAY)).toBeUndefined();
    });
  });
});

/**
 * A store held in memory at `coordinates`, answering the way the real one
 * answers.
 */
function fakeStore(
  objects: Record<string, string>,
  rollups: Record<string, string[]> = {},
  coordinates: RecordStore = STORE,
) {
  const created = new Map<string, Uint8Array>();
  const store: StoreAccess = {
    coordinates,
    list: (prefix) =>
      Promise.resolve(
        [...Object.keys(objects), ...created.keys()]
          .filter((name) => name.startsWith(prefix))
          .sort(),
      ),
    read: (objectName) => {
      const text = objects[objectName];
      if (text === undefined) throw new Error(`no such object ${objectName}`);
      return Promise.resolve(reportFromText(objectName, text));
    },
    readBytes: async (objectName) => {
      const stored = created.get(objectName);
      const text = stored === undefined
        ? objects[objectName]
        : await gunzipToText(stored);
      if (text === undefined) throw new Error(`no such object ${objectName}`);
      return new Blob([text]).stream();
    },
    create: (name, body) => {
      created.set(name, body);
      return Promise.resolve();
    },
    rollupShards: (day) => Promise.resolve(rollups[day]),
    token: () => "a token",
  };
  return { store, created };
}

const DAY = "2026/08/20";

/** One object holding one run of one test, at one commit. */
function object(
  commit: string,
  outcome: TestRecord["outcome"],
  at: string,
  branch = "main",
  file?: string,
  name = "space > writes",
): string {
  const record: TestRecord = {
    line: "record",
    test: { k: "unit", s: "memory", n: name },
    outcome,
    durationMs: 40,
    ...(file === undefined ? {} : { file }),
  };
  return buildObjectBody(
    ciContext(`report-${commit}-${outcome}`, commit, at, branch),
    [record],
  );
}

/** The context of one CI report, at one commit. */
function ciContext(
  reportId: string,
  commit: string,
  at: string,
  branch = "main",
): RunContext {
  return {
    schema: 1,
    line: "context",
    reportId,
    repo: "commonfabric/bakery",
    commit,
    dirty: false,
    branch,
    env: "ci",
    ci: {
      workflowRunId: commit,
      runAttempt: 1,
      workflow: "deno.yml",
      job: "Test (1/8)",
      event: branch === "main" ? "push" : "pull_request",
    },
    os: "linux",
    arch: "x86_64",
    denoVersion: "2.9.4",
    startedAt: at,
  };
}

/** One object holding one run of one test on somebody's workstation. */
function localObject(commit: string, at: string): string {
  const context: RunContext = {
    schema: 1,
    line: "context",
    reportId: `report-${commit}`,
    repo: "commonfabric/bakery",
    commit,
    dirty: false,
    branch: "fix-writes",
    env: "local",
    os: "linux",
    arch: "x86_64",
    denoVersion: "2.9.4",
    startedAt: at,
  };
  return buildObjectBody(context, [{
    line: "record",
    test: { k: "unit", s: "memory", n: "space > writes" },
    outcome: "fail",
    durationMs: 40,
  }]);
}

/**
 * One object holding what one lane measured about itself: a capability
 * it opened, and both halves of one batch.
 *
 * `placeless` leaves the run naming no branch, which is a group the fold cannot
 * place and therefore declines. `batch` set to false writes none of the batch's
 * measurements beyond what it spent, which is what a lane killed part way
 * through a batch leaves, and gives a model with a capability setup in it and
 * no suite. `projected` adds what the packer charged for the batch, and `whole`
 * what the lane recorded of its work as a whole.
 */
function laneObject(
  commit: string,
  at: string,
  {
    ran = 40,
    spent = 92,
    units = 1,
    placeless = false,
    batch = true,
    measured = false,
    projected = undefined as number | undefined,
    hooks = undefined as number | undefined,
    whole = undefined as
      | { spent: number; projected: number; bound: number }
      | undefined,
  } = {},
): string {
  const context: RunContext = {
    schema: 1,
    line: "context",
    reportId: `report-${commit}`,
    repo: "commonfabric/bakery",
    commit,
    dirty: false,
    ...(placeless ? {} : { branch: "main" }),
    env: "ci",
    ci: {
      workflowRunId: commit,
      runAttempt: 1,
      workflow: "deno.yml",
      job: "Lane 1",
      event: "push",
    },
    os: "linux",
    arch: "x86_64",
    denoVersion: "2.9.4",
    startedAt: at,
  };
  const figure = (name: string, ms: number): TestRecord => ({
    line: "record",
    test: { k: "gate", s: "ci", n: name },
    outcome: "pass",
    durationMs: ms,
  });
  return buildObjectBody(context, [
    figure("ci-lane setup fuse", 14_800),
    figure(batchMeasurementName("workspace-unit", measured), spent * 1000),
    ...(batch
      ? [
        figure(
          batchMeasurementName("workspace-unit", measured, "ran"),
          ran * 1000,
        ),
        figure(
          batchMeasurementName("workspace-unit", measured, "units"),
          units,
        ),
        figure(batchMeasurementName("workspace-unit", measured, "passes"), 1),
      ]
      : []),
    ...(projected === undefined ? [] : [
      figure(
        batchMeasurementName("workspace-unit", measured, "projected"),
        projected * 1000,
      ),
    ]),
    ...(hooks === undefined ? [] : [
      figure(
        hooksMeasurementName(
          "workspace-unit",
          measured,
          "runtime/memory/test/space.test.ts",
        ),
        hooks * 1000,
      ),
    ]),
    ...(whole === undefined ? [] : [
      figure(laneMeasurementName("spent"), whole.spent * 1000),
      figure(laneMeasurementName("projected"), whole.projected * 1000),
      figure(laneMeasurementName("bound"), whole.bound * 1000),
    ]),
  ]);
}

/** The two runs a fresh store is seeded with: a failure, then its fix. */
function seed(): Record<string, string> {
  return {
    [CI(DAY, "1")]: object("c1", "fail", "2026-08-20T01:00:00.000Z"),
    [CI(DAY, "2")]: object("c2", "pass", "2026-08-20T02:00:00.000Z"),
  };
}

describe("publish()", () => {
  const NOW = new Date("2026-08-20T12:00:00.000Z");

  /** A later run of the same day, whose manifest sorts after the first. */
  const LATER = new Date("2026-08-20T13:00:00.000Z");

  it("returns 2 having printed its usage, and reads nothing, for arguments it does not understand", async () => {
    const { store, created } = fakeStore(seed());
    const said = await saying(
      () =>
        publish(["--days", "0"], {
          store,
          now: NOW,
          repository: BAKERY,
          previousManifest: () => {
            throw new Error("an unreadable command line reads no manifest");
          },
        }).then((code) => expect(code).toBe(2)),
      "error",
    );
    expect(said).toContain("usage: publish ");
    expect(created.size).toBe(0);
  });

  it("refuses a first run that was not asked for", async () => {
    // An absent aggregate is either a genuine first run or one that went
    // missing, and an incremental run cannot tell the two apart.
    const { store, created } = fakeStore(seed());
    expect(
      await publish(["--days", "1"], {
        store,
        now: NOW,
        repository: {
          ...BAKERY,
          topology: suites,
        },
        previousManifest: noPrevious,
      }),
    )
      .toBe(1);
    expect(created.size).toBe(0);
  });

  it("reads and creates under the areas of the repository it publishes for", async () => {
    // The areas of `BAKERY` hold a submission of a test of their own, so
    // a run that read them, or created there, would show it.

    const repository = testRepository({
      name: "commonfabric/pantry",
      topology: suites,
    });
    const other = repository.store;
    const { store, created } = fakeStore(
      {
        [`${other.records}/submissions/ci/v1/${DAY}/run-1-a.ndjson`]: object(
          "c1",
          "fail",
          "2026-08-20T01:00:00.000Z",
        ),
        [`${other.records}/submissions/ci/v1/${DAY}/run-2-a.ndjson`]: object(
          "c2",
          "pass",
          "2026-08-20T02:00:00.000Z",
        ),
        [CI(DAY, "3")]: object(
          "c3",
          "pass",
          "2026-08-20T03:00:00.000Z",
          "main",
          undefined,
          "space > reads",
        ),
      },
      {},
      other,
    );
    expect(
      await publish(["--bootstrap", "--days", "1"], {
        repository,
        store,
        now: NOW,
        previousManifest: noPrevious,
      }),
    ).toBe(0);
    const names = [...created.keys()];
    expect(names).toHaveLength(2);
    expect(
      names.filter((name) =>
        name.startsWith(`${manifestPrefix(other)}/manifest-`)
      ),
    ).toHaveLength(1);
    expect(names.filter((name) => name.startsWith(`${statePrefix(other)}/`)))
      .toHaveLength(1);
    expect(names.filter((name) =>
      name.startsWith(`${STORE.selection}/`) ||
      name.startsWith(`${STORE.records}/`)
    )).toEqual([]);
    expect(await newestManifest(created)).toEqual(["space > writes"]);
  });

  it("writes a manifest and a state from a bootstrap", async () => {
    const { store, created } = fakeStore(seed());
    expect(
      await publish(["--bootstrap", "--days", "1"], {
        store,
        now: NOW,
        repository: {
          ...BAKERY,
          topology: suites,
        },
        previousManifest: noPrevious,
      }),
    )
      .toBe(0);
    const names = [...created.keys()];
    const manifestName = names.find((name) => name.includes("/manifest-"));
    expect(manifestName).toBeDefined();
    expect(names.some((name) => name.includes("/state/"))).toBe(true);

    const manifest = parseManifest(
      await gunzipToText(created.get(manifestName!)!),
    );
    expect(manifest).toBeDefined();
    expect(manifest!.entries.length).toBe(1);
    // The suite and the unit are the topology's, which is what a lane
    // looks a suite up by and what the packer charges overheads to. A
    // surface derived from the record's own kind and scope would match
    // no suite the tree holds, and every selection naming it would be
    // dropped for naming a suite that does not exist.
    expect(manifest!.entries[0]!.suite).toBe("workspace-unit");
    expect(manifest!.entries[0]!.unit).toBe(
      "runtime/memory/test/space.test.ts",
    );
    // The failure at c1 that c2 went on to fix is a new real test failure
    // on main, and one there is weighted by where it happened. The weight
    // is held above zero, since against a weight of zero this would hold
    // just as well for a new real test failure never counted.
    expect(TEST_DIALS.NEW_REAL_TEST_FAILURE_WEIGHT_MAIN).toBeGreaterThan(0);
    expect(manifest!.entries[0]!.inputs.catches).toBe(
      TEST_DIALS.NEW_REAL_TEST_FAILURE_WEIGHT_MAIN,
    );
  });

  it("scores a coverage gate's record and packs it in no lane", async () => {
    // A gate is a verdict the job joining the lanes reaches, so the
    // publisher scores it like a test and leaves it out of the lanes it
    // packs for reference.

    const measured: Suite = {
      ...TOPOLOGY[0]!,
      measured: [{
        member: "runtime/memory",
        reachedBy: ["runtime/memory/"],
        units: [UNIT],
      }],
    };
    const gate = {
      k: "gate",
      s: "memory",
      n: "coverage-gate workspace-unit/runtime/memory",
    };
    const objects = seed();
    objects[CI(DAY, "3")] = buildObjectBody(
      ciContext("report-c2-gate", "c2", "2026-08-20T02:00:00.000Z"),
      [{ line: "record", test: gate, outcome: "pass", durationMs: 3 }],
    );
    const { store, created } = fakeStore(objects);
    await publish(["--bootstrap", "--days", "1"], {
      store,
      now: NOW,
      repository: {
        ...BAKERY,
        topology: () =>
          Promise.resolve([measured, coverageGateSuite([measured], [MEMORY])]),
      },
      previousManifest: noPrevious,
    });
    const manifest = await publishedManifest(created);
    expect(
      manifest.entries.filter((entry) => entry.suite === "coverage-gate")
        .map((entry) => [entry.test, entry.unit]),
    ).toEqual([[gate, "workspace-unit/runtime/memory"]]);
    expect(manifest.lanes.flatMap((lane) => lane.batches.map((b) => b.suite)))
      .not.toContain("coverage-gate");
    expect(manifest.lanes.flatMap((lane) => lane.batches.map((b) => b.suite)))
      .toContain("workspace-unit");
  });

  it("publishes what a lane costs beyond the tests it runs", async () => {
    const objects = seed();
    objects[CI(DAY, "3")] = laneObject("c3", "2026-08-20T03:00:00.000Z");
    const { store, created } = fakeStore(objects);
    await publish(["--bootstrap", "--days", "1"], {
      store,
      now: NOW,
      repository: {
        ...BAKERY,
        topology: suites,
      },
      previousManifest: noPrevious,
    });
    const manifest = await publishedManifest(created);
    expect(manifest.calibration.setupCost).toEqual({ fuse: 14.8 });
    // The lane spent 92 seconds on a batch of one unit whose own tests
    // took 40. With one observation there is nothing to say about how
    // much of the 52 between them was the batch and how much was the
    // unit inside it, so the unit carries it: charging it there errs
    // high for a lane packing more units than that batch held.
    expect(manifest.calibration.suites["workspace-unit"])
      .toEqual({ overhead: 0, correction: 1, unitOverhead: 52 });
  });

  it("publishes what each unit's hooks take, and keeps them for the next run", async () => {
    const objects = seed();
    objects[CI(DAY, "3")] = laneObject("c3", "2026-08-20T03:00:00.000Z", {
      hooks: 7.5,
    });
    const { store, created } = fakeStore(objects);
    await publish(["--bootstrap", "--days", "1"], {
      store,
      now: NOW,
      repository: {
        ...BAKERY,
        topology: suites,
      },
      previousManifest: noPrevious,
    });
    const manifest = await publishedManifest(created);
    expect(
      manifest.calibration.suites["workspace-unit"]?.unitHooks?.[
        "runtime/memory/test/space.test.ts"
      ],
    ).toBeCloseTo(7.5, 0);
    const state = [...created.keys()].find((name) => name.includes("/state/"));
    const aggregate = JSON.parse(await gunzipToText(created.get(state!)!));
    expect(Object.keys(aggregate.hooks)).toEqual([
      hooksMeasurementName(
        "workspace-unit",
        false,
        "runtime/memory/test/space.test.ts",
      ),
    ]);
  });

  it("publishes how far the model a lane was packed by was out", async () => {
    // The batch spent 92 seconds against a charge of 46, and the lane 280
    // against a projection of 250 and a bound of 260. The previous
    // manifest held one identity too long for any lane, and charged the
    // suite nothing.
    const objects = seed();
    objects[CI(DAY, "3")] = laneObject("c3", "2026-08-20T03:00:00.000Z", {
      projected: 46,
      whole: { spent: 280, projected: 250, bound: 260 },
    });
    const previous = sampleManifest({
      generatedAt: "2026-08-20T08:00:00.000Z",
      unschedulable: [{
        test: { k: "unit", s: "memory", n: "space > is slow" },
        suite: "workspace-unit",
        cost: 400,
      }],
    });
    const { store, created } = fakeStore(objects);
    const said = await saying(() =>
      publish(["--bootstrap", "--days", "1"], {
        store,
        now: NOW,
        repository: {
          ...BAKERY,
          topology: suites,
        },
        previousManifest: () => Promise.resolve(previous),
      })
    );
    expect((await publishedManifest(created)).health).toEqual({
      suites: {
        // The unit's 52 seconds, since `deno` costs nothing to open.
        "workspace-unit": {
          fixed: 52,
          tooLong: 0,
          batches: 1,
          ratio: { median: 2, p90: 2 },
        },
      },
      lanes: { observed: 1, pastBound: 1, projectedInside: 1, overran: 1 },
      previous: {
        generatedAt: "2026-08-20T08:00:00.000Z",
        suites: { "workspace-unit": { fixed: 0, tooLong: 1 } },
      },
      tooLongBaseline: 1,
      alarms: [],
    });
    expect(said).toContain(
      "test selection: workspace-unit: a lane pays 52s to hold it (was 0s); " +
        "0 too long for any lane (was 1)",
    );
  });

  it("publishes a model whose health it finds broken", async () => {
    // Nothing obeys the health, so the manifest is created, and the
    // publish succeeds.
    const objects = seed();
    objects[CI(DAY, "3")] = laneObject("c3", "2026-08-20T03:00:00.000Z", {
      spent: 900,
    });
    const { store, created } = fakeStore(objects);
    const said = await saying(() =>
      publish(["--bootstrap", "--days", "1"], {
        store,
        now: NOW,
        repository: {
          ...BAKERY,
          topology: suites,
        },
        previousManifest: noPrevious,
      })
    );
    expect(said).toContain(
      "test selection: the cost model is broken: workspace-unit: a lane " +
        "pays 14m20s before it runs any of it",
    );
    expect(await publishedManifest(created)).toBeDefined();
  });

  it("publishes what a lane costs with coverage on apart from without", async () => {
    // The batch with coverage on took the same tests 150 seconds where
    // the one without took 92, so the unit is charged 110 with it on and
    // 52 with it off.
    const objects = seed();
    objects[CI(DAY, "3")] = laneObject("c3", "2026-08-20T03:00:00.000Z");
    objects[CI(DAY, "4")] = laneObject("c4", "2026-08-20T04:00:00.000Z", {
      spent: 150,
      measured: true,
    });
    const { store, created } = fakeStore(objects);
    const said = await saying(() =>
      publish(["--bootstrap", "--days", "1"], {
        store,
        now: NOW,
        repository: {
          ...BAKERY,
          topology: suites,
        },
        previousManifest: noPrevious,
      })
    );
    const manifest = await publishedManifest(created);
    expect(manifest.calibration.suites).toEqual({
      "workspace-unit": { overhead: 0, correction: 1, unitOverhead: 52 },
    });
    expect(manifest.calibration.suitesWithCoverage).toEqual({
      "workspace-unit": { overhead: 0, correction: 1, unitOverhead: 110 },
    });
    expect(said).toContain(
      "holds 1 suite(s) and 1 capability setup(s), and 1 of those suite(s) " +
        "have a cost with coverage on",
    );
  });

  it("counts a suite fitted only with coverage on among the suites", async () => {
    const objects = seed();
    objects[CI(DAY, "3")] = laneObject("c3", "2026-08-20T03:00:00.000Z", {
      measured: true,
    });
    const { store } = fakeStore(objects);
    const said = await saying(() =>
      publish(["--bootstrap", "--days", "1"], {
        store,
        now: NOW,
        repository: {
          ...BAKERY,
          topology: suites,
        },
        previousManifest: noPrevious,
      })
    );
    expect(said).toContain(
      "holds 1 suite(s) and 1 capability setup(s), and 1 of those suite(s) " +
        "have a cost with coverage on",
    );
    expect(said).not.toContain("no suite has a measured cost");
  });

  it("publishes a cost model the manifest reader will carry", async () => {
    // A correction at or below zero is refused, and the whole manifest is
    // refused with it, so one suite whose batches held more and more
    // test time while spending less and less would leave every lane
    // reading no manifest at all.
    const objects = seed();
    [[30, 300], [60, 200], [90, 100]].forEach(([ran, spent], lane) => {
      objects[CI(DAY, `lane-${lane}`)] = laneObject(
        `c-lane-${lane}`,
        `2026-08-20T0${lane + 3}:00:00.000Z`,
        { ran, spent },
      );
    });
    const { store, created } = fakeStore(objects);
    await publish(["--bootstrap", "--days", "1"], {
      store,
      now: NOW,
      repository: {
        ...BAKERY,
        topology: suites,
      },
      previousManifest: noPrevious,
    });
    const name = [...created.keys()].find((one) => one.includes("/manifest-"))!;
    const manifest = parseManifest(await gunzipToText(created.get(name)!));
    expect(manifest).toBeDefined();
    expect(manifest!.calibration.suites["workspace-unit"]!.correction)
      .toBeGreaterThan(0);
  });

  it("says so when no lane measurement reached the cost model", async () => {
    // Every cause ends in the same empty map — no lane has run, none
    // recorded what it measured, the fold declines the records of the
    // ones that did, or the fold stopped reading a figure. A manifest
    // carrying the empty map says none of that on its own.
    const { store } = fakeStore(seed());
    const said = await saying(() =>
      publish(["--bootstrap", "--days", "1"], {
        store,
        now: NOW,
        repository: {
          ...BAKERY,
          topology: suites,
        },
        previousManifest: noPrevious,
      })
    );
    expect(said).toContain("the cost model holds 0 suite(s) and 0 capability");
    expect(said).toContain(
      "no suite has a measured cost in the last " +
        `${TEST_DIALS.COST_WINDOW_DAYS} day(s)`,
    );
    expect(said).toContain("charged nothing for holding one or for opening");
  });

  it("names the lane measurements it had to decline", async () => {
    // The distinction an operator can act on: a lane that ran and whose
    // measurement cannot be read, rather than a lane that has not run.
    const objects = seed();
    objects[CI(DAY, "3")] = laneObject("c3", "2026-08-20T03:00:00.000Z", {
      placeless: true,
    });
    const { store } = fakeStore(objects);
    const said = await saying(() =>
      publish(["--bootstrap", "--days", "1"], {
        store,
        now: NOW,
        repository: {
          ...BAKERY,
          topology: suites,
        },
        previousManifest: noPrevious,
      })
    );
    expect(said).toContain(
      "no suite has a measured cost in the last " +
        `${TEST_DIALS.COST_WINDOW_DAYS} day(s)`,
    );
    expect(said).toContain("5 lane measurement(s) this run read");
    expect(said).toContain("the fold could not place");
  });

  it("warns for a model holding a setup and no suite", async () => {
    // What a lane is charged for holding a suite at all is the suite's
    // own figure, so a model with a capability setup in it and no suite
    // charges a lane nothing for the batch it runs.
    const objects = seed();
    objects[CI(DAY, "3")] = laneObject("c3", "2026-08-20T03:00:00.000Z", {
      batch: false,
    });
    const { store } = fakeStore(objects);
    const said = await saying(() =>
      publish(["--bootstrap", "--days", "1"], {
        store,
        now: NOW,
        repository: {
          ...BAKERY,
          topology: suites,
        },
        previousManifest: noPrevious,
      })
    );
    expect(said).toContain("holds 0 suite(s) and 1 capability setup(s)");
    expect(said).toContain("no suite has a measured cost");
  });

  it("says what the cost model holds when a lane has measured it", async () => {
    const objects = seed();
    objects[CI(DAY, "3")] = laneObject("c3", "2026-08-20T03:00:00.000Z");
    const { store } = fakeStore(objects);
    const said = await saying(() =>
      publish(["--bootstrap", "--days", "1"], {
        store,
        now: NOW,
        repository: {
          ...BAKERY,
          topology: suites,
        },
        previousManifest: noPrevious,
      })
    );
    expect(said).toContain("the cost model holds 1 suite(s) and 1 capability");
    expect(said).not.toContain("overruns");
  });

  it("publishes an empty cost model when no lane has measured one", async () => {
    const { store, created } = fakeStore(seed());
    await publish(["--bootstrap", "--days", "1"], {
      store,
      now: NOW,
      repository: {
        ...BAKERY,
        topology: suites,
      },
      previousManifest: noPrevious,
    });
    const manifest = await publishedManifest(created);
    expect(manifest.calibration.setupCost).toEqual({});
    expect(manifest.calibration.suites).toEqual({});
  });

  it("builds a manifest from test records alone, charging lanes by the dials", async () => {
    // Every lane reads the manifest, so a store holding test records and
    // no lane measurement still yields one: its entries cost what the
    // tests' passing runs took, and a lane is charged only the prologue
    // the dials set. The prologue is set apart from `TEST_DIALS` so that
    // a constant would not pass for the dial.

    const dials = { ...TEST_DIALS, LANE_PROLOGUE_SECONDS: 31 };
    const record = (
      name: string,
      outcome: TestRecord["outcome"],
      durationMs: number,
    ): TestRecord => ({
      line: "record",
      test: { k: "unit", s: "memory", n: name },
      outcome,
      durationMs,
    });
    const objects = {
      [CI(DAY, "1")]: buildObjectBody(
        ciContext("report-c1", "c1", "2026-08-20T01:00:00.000Z"),
        [record("space > writes", "fail", 9_000)],
      ),
      [CI(DAY, "2")]: buildObjectBody(
        ciContext("report-c2", "c2", "2026-08-20T02:00:00.000Z"),
        [
          record("space > writes", "pass", 1_200),
          record("space > reads", "pass", 300),
        ],
      ),
    };
    const published = async (from: Record<string, string>) => {
      const { store, created } = fakeStore(from);
      expect(
        await publish(["--bootstrap", "--days", "1"], {
          store,
          now: NOW,
          repository: { ...BAKERY, dials },
          previousManifest: noPrevious,
        }),
      ).toBe(0);
      return await publishedManifest(created);
    };
    // To the millisecond, since a cost is the top of the duration bucket
    // its passing runs fell in, a little over what they took.
    const costs = (manifest: Awaited<ReturnType<typeof published>>) =>
      manifest.entries.map((entry) => [
        entry.test.n,
        Math.round(entry.cost * 1000) / 1000,
      ]).sort();
    const fallback = {
      setupCost: {},
      suites: {},
      suitesWithCoverage: {},
      prologue: 31,
    };

    const unmeasured = await published(objects);
    expect(costs(unmeasured)).toEqual([
      ["space > reads", 0.304],
      ["space > writes", 1.218],
    ]);
    expect(unmeasured.calibration).toEqual(fallback);

    const measured = await published({
      ...objects,
      [CI(DAY, "3")]: laneObject("c3", "2026-08-20T03:00:00.000Z"),
    });
    expect(costs(measured)).toEqual(costs(unmeasured));
    expect(measured.calibration).not.toEqual(fallback);
  });

  it("leaves out an identity no suite claims, and says how many", async () => {
    // Nothing can be asked to run it, so carrying it would put an entry
    // in the manifest that every pass would consider and no lane could
    // place. Saying how many there are is what keeps that visible.
    const lines: string[] = [];
    const log = console.log;
    console.log = (line: string) => lines.push(line);
    const { store, created } = fakeStore(seed());
    try {
      await publish(["--bootstrap", "--days", "1"], {
        store,
        now: NOW,
        repository: {
          ...BAKERY,
          topology: () => Promise.resolve([]),
        },
        previousManifest: noPrevious,
      });
    } finally {
      console.log = log;
    }
    const manifestName = [...created.keys()].find((name) =>
      name.includes("/manifest-")
    );
    const manifest = parseManifest(
      await gunzipToText(created.get(manifestName!)!),
    );
    expect(manifest!.entries).toEqual([]);
    expect(lines.join("\n")).toContain(
      "no suite claims 1 identities",
    );
  });

  it("keeps an identity the newest window did not read", async () => {
    // What a run reads decides what it folds, and it used to decide what
    // the manifest held: an identity whose records all sat outside the
    // window left the manifest, while the scores it had always had
    // stayed in the aggregate. The exploration draw picks from the
    // manifest, so a test that has gone a long time without running is
    // exactly the one the draw stops being able to reach.
    const objects: Record<string, string> = {
      [CI("2026/08/01", "1")]: object(
        "c1",
        "pass",
        "2026-08-01T01:00:00.000Z",
        "main",
        UNIT,
        "space > reads",
      ),
      [CI(DAY, "1")]: object(
        "c2",
        "pass",
        "2026-08-20T01:00:00.000Z",
        "main",
        UNIT,
      ),
    };
    const { store, created } = fakeStore(objects);
    await publish(["--bootstrap", "--days", "60"], {
      store,
      now: NOW,
      repository: {
        ...BAKERY,
        topology: needsFile,
      },
      previousManifest: noPrevious,
    });
    expect(await newestManifest(created)).toEqual([
      "space > reads",
      "space > writes",
    ]);
    objects[CI(DAY, "2")] = object(
      "c3",
      "pass",
      "2026-08-20T02:00:00.000Z",
      "main",
      UNIT,
    );
    await publish(["--days", "1"], {
      store,
      now: LATER,
      repository: {
        ...BAKERY,
        topology: needsFile,
      },
      previousManifest: noPrevious,
    });
    expect(await newestManifest(created)).toEqual([
      "space > reads",
      "space > writes",
    ]);
  });

  it("holds the corpus through a run that folds nothing new", async () => {
    // The same defect at its limit. A window holding no object the
    // aggregate did not already have left the run with no surfaces at
    // all, so it placed nothing, published a manifest with no entries,
    // and that manifest became the newest one.
    const objects: Record<string, string> = {
      [CI(DAY, "1")]: object(
        "c1",
        "pass",
        "2026-08-20T01:00:00.000Z",
        "main",
        UNIT,
      ),
    };
    const { store, created } = fakeStore(objects);
    await publish(["--bootstrap", "--days", "1"], {
      store,
      now: NOW,
      repository: {
        ...BAKERY,
        topology: needsFile,
      },
      previousManifest: noPrevious,
    });
    await publish(["--days", "1"], {
      store,
      now: LATER,
      repository: {
        ...BAKERY,
        topology: needsFile,
      },
      previousManifest: noPrevious,
    });
    expect(await newestManifest(created)).toEqual(["space > writes"]);
  });

  describe("the commit a manifest names", () => {
    const BUILT = "a".repeat(40);
    const REBUILT = "b".repeat(40);
    const at = (commit: string) => () => Promise.resolve(commit);

    it("is the checked-out commit, not the commit of a report it read", async () => {
      // The seeded reports ran on `main` at c1 and c2. The suites are
      // read from the checkout, so the checkout's commit is the one the
      // manifest's topology was enumerated at.
      const { store, created } = fakeStore(seed());
      await publish(["--bootstrap", "--days", "1"], {
        repository: { ...BAKERY, topology: suites },
        store,
        now: NOW,
        checkout: at(BUILT),
        previousManifest: noPrevious,
      });
      expect((await newestPublished(created)).commit).toBe(BUILT);
    });

    it("is the checked-out commit through a run that reads no new report", async () => {
      // The second run's window holds only objects the aggregate already
      // folded, so it reads no report from `main` at all.
      const { store, created } = fakeStore(seed());
      await publish(["--bootstrap", "--days", "1"], {
        repository: { ...BAKERY, topology: suites },
        store,
        now: NOW,
        checkout: at(BUILT),
        previousManifest: noPrevious,
      });
      await publish(["--days", "1"], {
        repository: { ...BAKERY, topology: suites },
        store,
        now: LATER,
        checkout: at(REBUILT),
        previousManifest: noPrevious,
      });
      const manifests = [...created.keys()]
        .filter((name) => name.includes("/manifest-"));
      expect(manifests.length).toBe(2);
      expect((await newestPublished(created)).commit).toBe(REBUILT);
    });

    it("creates nothing when the checkout names no commit", async () => {
      const { store, created } = fakeStore(seed());
      let code: number | undefined;
      const warned = await saying(async () => {
        code = await publish(["--bootstrap", "--days", "1"], {
          repository: { ...BAKERY, topology: suites },
          store,
          now: NOW,
          checkout: () => Promise.reject(new Error("not a git repository")),
          previousManifest: noPrevious,
        });
      }, "warn");
      expect(code).toBe(1);
      expect(warned).toContain("not a git repository");
      expect(created.size).toBe(0);
    });
  });

  it("leaves out an identity whose carried file is no longer a unit", async () => {
    // The file the aggregate carries says what was recorded, not that
    // the tree still holds it. The topology is asked again every run, so
    // an identity it can no longer place leaves the manifest and is
    // counted rather than staying on the strength of what it once
    // recorded.
    const objects: Record<string, string> = {
      [CI(DAY, "1")]: object(
        "c1",
        "pass",
        "2026-08-20T01:00:00.000Z",
        "main",
        UNIT,
      ),
    };
    const { store, created } = fakeStore(objects);
    await publish(["--bootstrap", "--days", "1"], {
      store,
      now: NOW,
      repository: {
        ...BAKERY,
        topology: needsFile,
      },
      previousManifest: noPrevious,
    });
    expect(await newestManifest(created)).toEqual(["space > writes"]);
    const lines = await saying(() =>
      publish(["--days", "1"], {
        store,
        now: LATER,
        repository: {
          ...BAKERY,
          topology: lostUnit,
        },
        previousManifest: noPrevious,
      })
    );
    expect(await newestManifest(created)).toEqual([]);
    expect(lines).toContain("no suite claims 1 identities");
  });

  it("keeps an identity placed by name through a window it did not run in", async () => {
    // A suite whose units are not files places an identity by the name
    // its records carry, so the aggregate holds no file for it and the
    // seeded surface is the identity's own name. That path has to span
    // the window the same way the file-backed one does, and it is the
    // one every identity travels while an aggregate written before the
    // files fills in.
    const objects: Record<string, string> = {
      [CI(DAY, "1")]: object("c1", "pass", "2026-08-20T01:00:00.000Z"),
    };
    const { store, created } = fakeStore(objects);
    await publish(["--bootstrap", "--days", "1"], {
      store,
      now: NOW,
      repository: {
        ...BAKERY,
        topology: suites,
      },
      previousManifest: noPrevious,
    });
    expect(await newestManifest(created)).toEqual(["space > writes"]);
    await publish(["--days", "1"], {
      store,
      now: LATER,
      repository: {
        ...BAKERY,
        topology: suites,
      },
      previousManifest: noPrevious,
    });
    expect(await newestManifest(created)).toEqual(["space > writes"]);
  });

  it("carries a file into a run whose records do not name one", async () => {
    // A suite whose units are files places an identity by the file its
    // records named, and a report that could not name one says nothing
    // about which unit it is in. The file the aggregate carries is what
    // keeps that identity placed.
    const objects: Record<string, string> = {
      [CI(DAY, "1")]: object(
        "c1",
        "pass",
        "2026-08-20T01:00:00.000Z",
        "main",
        UNIT,
      ),
    };
    const { store, created } = fakeStore(objects);
    await publish(["--bootstrap", "--days", "1"], {
      store,
      now: NOW,
      repository: {
        ...BAKERY,
        topology: needsFile,
      },
      previousManifest: noPrevious,
    });
    objects[CI(DAY, "2")] = object("c2", "pass", "2026-08-20T02:00:00.000Z");
    await publish(["--days", "1"], {
      store,
      now: LATER,
      repository: {
        ...BAKERY,
        topology: needsFile,
      },
      previousManifest: noPrevious,
    });
    expect(await newestManifest(created)).toEqual(["space > writes"]);
  });

  it("carries what each configuration declares unavailable", async () => {
    // A lane reads it to say why a test is absent. Without it the test
    // looks merely unrecorded, which is reported and never failed on.
    const { store, created } = fakeStore(seed());
    await publish(["--bootstrap", "--days", "1"], {
      store,
      now: NOW,
      repository: {
        ...BAKERY,
        topology: () =>
          Promise.resolve([{
            ...TOPOLOGY[0]!,
            variant: "server-execution",
            unavailable: [{
              unit: "runtime/memory/test/space.test.ts",
              leafName: "space > writes a fact",
              phase: "phase-2",
              reason: "the ON arm cannot run it yet",
            }],
          }]),
      },
      previousManifest: noPrevious,
    });
    const manifestName = [...created.keys()].find((name) =>
      name.includes("/manifest-")
    );
    const manifest = parseManifest(
      await gunzipToText(created.get(manifestName!)!),
    );
    expect(manifest!.unavailable).toEqual([{
      suite: "workspace-unit",
      variant: "server-execution",
      unit: "runtime/memory/test/space.test.ts",
      leafName: "space > writes a fact",
      phase: "phase-2",
      reason: "the ON arm cannot run it yet",
    }]);
  });

  it("says how many identities measure a suite rather than a unit", async () => {
    // An overlapping whole-invocation record names no unit, so nothing
    // can be asked to run one, and it must not be summed with the steps
    // inside it either.
    const lines: string[] = [];
    const log = console.log;
    console.log = (line: string) => lines.push(line);
    const { store } = fakeStore(seed());
    try {
      await publish(["--bootstrap", "--days", "1"], {
        store,
        now: NOW,
        repository: {
          ...BAKERY,
          topology: () =>
            Promise.resolve([{
              ...TOPOLOGY[0]!,
              locate: () => ({ level: "suite" as const }),
            }]),
        },
        previousManifest: noPrevious,
      });
    } finally {
      console.log = log;
    }
    expect(lines.join("\n")).toContain(
      "1 identities measure a whole invocation",
    );
  });

  it("folds from the state it left rather than the objects again", async () => {
    const { store, created } = fakeStore(seed());
    await publish(["--bootstrap", "--days", "1"], {
      store,
      now: NOW,
      repository: {
        ...BAKERY,
        topology: suites,
      },
      previousManifest: noPrevious,
    });
    const first = created.size;
    const readObjects: string[] = [];
    const watched: StoreAccess = {
      ...store,
      read: (name) => {
        readObjects.push(name);
        return store.read(name);
      },
    };
    expect(
      await publish(["--days", "1"], {
        store: watched,
        now: NOW,
        repository: {
          ...BAKERY,
          topology: suites,
        },
        previousManifest: noPrevious,
      }),
    )
      .toBe(0);
    expect(readObjects).toEqual([]);
    expect(created.size).toBeGreaterThan(first);
  });

  it("refuses to publish when the state area cannot be listed", async () => {
    const { store, created } = fakeStore(seed());
    const broken: StoreAccess = {
      ...store,
      list: (prefix) =>
        prefix.includes("/state")
          ? Promise.reject(new Error("unreachable"))
          : store.list(prefix),
    };
    expect(
      await publish(["--days", "1"], {
        store: broken,
        now: NOW,
        repository: {
          ...BAKERY,
          topology: suites,
        },
        previousManifest: noPrevious,
      }),
    )
      .toBe(1);
    expect(created.size).toBe(0);
  });

  it("refuses to publish from a window it could only partly read", async () => {
    const { store, created } = fakeStore(seed());
    await publish(["--bootstrap", "--days", "1"], {
      store,
      now: NOW,
      repository: {
        ...BAKERY,
        topology: suites,
      },
      previousManifest: noPrevious,
    });
    const after = created.size;
    const broken: StoreAccess = {
      ...store,
      read: () => Promise.reject(new Error("that object is gone")),
      list: (prefix) =>
        prefix.includes("/state")
          ? store.list(prefix)
          : Promise.resolve([CI(DAY, "9")]),
    };
    expect(
      await publish(["--days", "1"], {
        store: broken,
        now: NOW,
        repository: {
          ...BAKERY,
          topology: suites,
        },
        previousManifest: noPrevious,
      }),
    )
      .toBe(1);
    expect(created.size).toBe(after);
  });

  it("creates nothing at all for a dry run", async () => {
    const { store, created } = fakeStore(seed());
    const code = await publish(["--bootstrap", "--days", "1", "--dry-run"], {
      store,
      now: NOW,
      repository: {
        ...BAKERY,
        topology: suites,
      },
      previousManifest: noPrevious,
    });
    expect(code).toBe(0);
    expect(created.size).toBe(0);
  });

  it("creates nothing without a credential", async () => {
    const { store, created } = fakeStore(seed());
    const anonymous: StoreAccess = { ...store, token: () => undefined };
    const code = await publish(["--bootstrap", "--days", "1"], {
      store: anonymous,
      now: NOW,
      repository: {
        ...BAKERY,
        topology: suites,
      },
      previousManifest: noPrevious,
    });
    expect(created.size).toBe(0);
    expect(code).toBe(0);
  });

  describe("--create", () => {
    /** A directory a dry run of a bootstrap wrote, and what it wrote. */
    async function staged() {
      const dir = await Deno.makeTempDir();
      const { store, created } = fakeStore(seed());
      const code = await publish([
        "--bootstrap",
        "--days",
        "1",
        "--dry-run",
        "--out",
        dir,
      ], {
        store,
        now: NOW,
        repository: {
          ...BAKERY,
          topology: suites,
        },
        previousManifest: noPrevious,
      });
      expect(code).toBe(0);
      expect(created.size).toBe(0);
      return {
        dir,
        manifest: await Deno.readTextFile(join(dir, "manifest.json")),
        state: await Deno.readTextFile(join(dir, "state.json")),
      };
    }

    it("creates the manifest and the state a dry run wrote", async () => {
      const { dir, manifest, state } = await staged();
      const { store, created } = fakeStore({});
      try {
        // The workflow's create step does not grant the publisher git.
        expect(
          await publish(["--create", dir], {
            repository: BAKERY,
            store,
            checkout: () => Promise.reject(new Error("git is not granted")),
          }),
        ).toBe(0);
      } finally {
        await Deno.remove(dir, { recursive: true });
      }
      const names = [...created.keys()];
      expect(names.length).toBe(2);
      // The two share the identifier that pairs a manifest with the
      // aggregate it was built from, and the state is filed under the day
      // the manifest was generated.
      const id = names[0]!.match(/-([0-9A-Z]{26})\.json\.gz$/)?.[1];
      expect(id).toBeDefined();
      expect(names[0]).toContain(
        `/manifest-${NOW.toISOString()}-${id}.json.gz`,
      );
      expect(names[1]).toBe(stateObjectName("2026-08-20", id!, STORE));
      // Compared as written rather than as parsed, so a field the parse
      // would drop is one this notices.
      expect(JSON.parse(await gunzipToText(created.get(names[0]!)!)))
        .toEqual(JSON.parse(manifest));
      expect(await gunzipToText(created.get(names[1]!)!)).toBe(state);
    });

    it("has read all of the aggregate before it creates anything", async () => {
      const { dir, state } = await staged();
      const { store, created } = fakeStore({});
      const path = join(dir, "state.json");
      // Longer than one read of the file takes.
      const long = state.replace(
        /\}$/,
        `,"extra":"${"x".repeat(1 << 20)}"}`,
      );
      await Deno.writeTextFile(path, long);
      const losing: StoreAccess = {
        ...store,
        create: async (name, body) => {
          await Deno.truncate(path, 0);
          await store.create(name, body);
        },
      };
      try {
        expect(
          await publish(["--create", dir], {
            repository: BAKERY,
            store: losing,
          }),
        ).toBe(0);
      } finally {
        await Deno.remove(dir, { recursive: true });
      }
      const stored = [...created.keys()].find((name) =>
        name.includes("/state/")
      );
      expect(await gunzipToText(created.get(stored!)!)).toBe(long);
    });

    it("creates nothing where the aggregate stops arriving", async () => {
      const { store, created } = fakeStore({});
      const failing = ReadableStream.from((function* () {
        yield new TextEncoder().encode('{"schema":');
        throw new TypeError("the disk was lost");
      })());
      await expect(create(store, sampleManifest(), failing)).rejects.toThrow(
        "the disk was lost",
      );
      expect(created.size).toBe(0);
    });

    it("creates nothing from a directory it did not write", async () => {
      const { dir } = await staged();
      const { store, created } = fakeStore({});
      try {
        await Deno.writeTextFile(join(dir, "manifest.json"), "{}");
        expect(
          await publish(["--create", dir], { repository: BAKERY, store }),
        ).toBe(1);
      } finally {
        await Deno.remove(dir, { recursive: true });
      }
      expect(created.size).toBe(0);
    });

    it("creates nothing from an aggregate it cannot read", async () => {
      const { dir } = await staged();
      const { store, created } = fakeStore({});
      const state = join(dir, "state.json");
      try {
        for (const text of ["[]", '{"schema":', ""]) {
          await Deno.writeTextFile(state, text);
          expect(
            await publish(["--create", dir], { repository: BAKERY, store }),
          ).toBe(1);
        }
        await Deno.remove(state);
        await expect(
          publish(["--create", dir], { repository: BAKERY, store }),
        ).rejects.toThrow(Deno.errors.NotFound);
      } finally {
        await Deno.remove(dir, { recursive: true });
      }
      expect(created.size).toBe(0);
    });

    it("creates nothing without a credential", async () => {
      const { dir } = await staged();
      const { store, created } = fakeStore({});
      const anonymous: StoreAccess = { ...store, token: () => undefined };
      try {
        expect(
          await publish(["--create", dir], {
            repository: BAKERY,
            store: anonymous,
          }),
        ).toBe(0);
      } finally {
        await Deno.remove(dir, { recursive: true });
      }
      expect(created.size).toBe(0);
    });
  });

  it("reports a malformed command line rather than publishing", async () => {
    const { store, created } = fakeStore(seed());
    expect(
      await publish(["--nonsense"], {
        store,
        now: NOW,
        repository: {
          ...BAKERY,
          topology: suites,
        },
        previousManifest: noPrevious,
      }),
    ).toBe(
      2,
    );
    expect(created.size).toBe(0);
  });
});

describe("publish() --out", () => {
  const NOW = new Date("2026-08-20T12:00:00.000Z");

  it("writes the manifest and the state it would have created", async () => {
    const out = await Deno.makeTempDir();
    try {
      const { store, created } = fakeStore(seed());
      const code = await publish([
        "--bootstrap",
        "--days",
        "1",
        "--dry-run",
        "--out",
        out,
      ], {
        store,
        now: NOW,
        repository: {
          ...BAKERY,
          topology: suites,
        },
        previousManifest: noPrevious,
      });
      expect(code).toBe(0);
      // A dry run creates nothing in the store, and the directory is how
      // the run's answer is looked at instead.
      expect(created.size).toBe(0);

      const manifest = parseManifest(
        await Deno.readTextFile(join(out, "manifest.json")),
      );
      expect(manifest?.entries.length).toBe(1);

      const state = JSON.parse(
        await Deno.readTextFile(join(out, "state.json")),
      );
      expect(Object.keys(state.states).length).toBe(1);
      expect(state.day).toBe("2026-08-20");
    } finally {
      await Deno.remove(out, { recursive: true });
    }
  });

  it("makes the directory when it does not exist yet", async () => {
    const parent = await Deno.makeTempDir();
    try {
      const out = join(parent, "a", "b");
      const { store } = fakeStore(seed());
      expect(
        await publish(
          ["--bootstrap", "--days", "1", "--dry-run", "--out", out],
          {
            store,
            now: NOW,
            repository: {
              ...BAKERY,
              topology: suites,
            },
            previousManifest: noPrevious,
          },
        ),
      ).toBe(0);
      expect((await Deno.stat(join(out, "manifest.json"))).isFile).toBe(true);
    } finally {
      await Deno.remove(parent, { recursive: true });
    }
  });
});

const ROLLUP = `bakery/test-records/aggregated/v1/${DAY}/shard-0.ndjson`;

describe("publish() over a day that has been compacted", () => {
  const NOW = new Date("2026-08-20T12:00:00.000Z");

  it("folds a bootstrap day from its rollup instead of its objects", async () => {
    const read: string[] = [];
    const { store } = fakeStore({
      ...seed(),
      [ROLLUP]: object("c3", "fail", "2026-08-20T03:00:00.000Z"),
    }, { [DAY]: [ROLLUP] });
    const watched: StoreAccess = {
      ...store,
      read: (name) => {
        read.push(name);
        return store.read(name);
      },
    };
    expect(
      await publish(["--bootstrap", "--days", "1"], {
        store: watched,
        now: NOW,
        repository: {
          ...BAKERY,
          topology: suites,
        },
        previousManifest: noPrevious,
      }),
    )
      .toBe(0);
    expect(read).toEqual([ROLLUP]);
  });

  it("asks nothing about a source and date already settled", async () => {
    // The receipt answers, so the store is not asked at all. It is the
    // rule that decides, rather than which flag the run was given.
    const { store } = fakeStore({
      ...seed(),
      [ROLLUP]: object("c3", "fail", "2026-08-20T03:00:00.000Z"),
    }, { [DAY]: [ROLLUP] });
    await publish(["--bootstrap", "--days", "1"], {
      store,
      now: NOW,
      repository: {
        ...BAKERY,
        topology: suites,
      },
      previousManifest: noPrevious,
    });
    const asked: string[] = [];
    const watched: StoreAccess = {
      ...store,
      rollupShards: (day) => {
        asked.push(day);
        return store.rollupShards(day);
      },
    };
    expect(
      await publish(["--days", "1"], {
        store: watched,
        now: NOW,
        repository: {
          ...BAKERY,
          topology: suites,
        },
        previousManifest: noPrevious,
      }),
    )
      .toBe(0);
    expect(asked).toEqual([]);
  });

  it("takes a rollup on an incremental run over a day it has not seen", async () => {
    // One rule, so a run catching up after an outage or a widened window
    // reaches a day the same way a bootstrap does. A flag is permission
    // to start from the new real test failures alone and a wider window,
    // not a second way to choose inputs.
    const older = "2026/08/19";
    const olderRollup =
      `bakery/test-records/aggregated/v1/${older}/shard-0.ndjson`;
    const { store } = fakeStore({
      ...seed(),
      [CI(older, "9")]: object("c9", "pass", "2026-08-19T01:00:00.000Z"),
      [olderRollup]: object("c9", "pass", "2026-08-19T01:00:00.000Z"),
    }, { [older]: [olderRollup] });
    // The first run's window holds only the day before the older one, so
    // the older one is a day the aggregate has never seen, and the next
    // run's window starts on it.
    expect(
      await publish(["--bootstrap", "--days", "1"], {
        store,
        now: new Date("2026-08-18T12:00:00.000Z"),
        repository: {
          ...BAKERY,
          topology: suites,
        },
        previousManifest: noPrevious,
      }),
    )
      .toBe(0);
    const read: string[] = [];
    const watched: StoreAccess = {
      ...store,
      read: (name) => {
        read.push(name);
        return store.read(name);
      },
    };
    expect(
      await publish(["--days", "2"], {
        store: watched,
        now: NOW,
        repository: {
          ...BAKERY,
          topology: suites,
        },
        previousManifest: noPrevious,
      }),
    )
      .toBe(0);
    expect(read).toContain(olderRollup);
    expect(read).not.toContain(CI(older, "9"));
  });

  it("stays on the raw path for a day it already holds raw objects from", async () => {
    // A rollup written afterwards would overlap those contributions, and
    // nothing in one of this format says by how much, so the pair that
    // has raw objects in the aggregate keeps taking raw ones.
    const { store } = fakeStore(seed());
    await publish(["--bootstrap", "--days", "1"], {
      store,
      now: NOW,
      repository: {
        ...BAKERY,
        topology: suites,
      },
      previousManifest: noPrevious,
    });
    const read: string[] = [];
    const asked: string[] = [];
    const later: StoreAccess = {
      ...store,
      // The rollup arrives after the raw objects were folded, which is
      // the order compaction runs in.
      rollupShards: (day) => {
        asked.push(day);
        return Promise.resolve(day === DAY ? [ROLLUP] : undefined);
      },
      read: (name) => {
        read.push(name);
        return store.read(name);
      },
    };
    expect(
      await publish(["--days", "1"], {
        store: later,
        now: NOW,
        repository: {
          ...BAKERY,
          topology: suites,
        },
        previousManifest: noPrevious,
      }),
    )
      .toBe(0);
    expect(read).not.toContain(ROLLUP);
    // Nor was the store asked: the aggregate already answers for the pair.
    expect(asked).toEqual([]);
  });

  it("judges a day's local submissions beside that day's rollup", async () => {
    // The default branch broke the test before the workstation run, and
    // was fixed on the next day. Folded after both rollup days, the
    // workstation failure would read as a change breaking a passing test.
    const EARLIER = "2026/08/19";
    const broken =
      `bakery/test-records/aggregated/v1/${EARLIER}/shard-0.ndjson`;
    const local = LOCAL(EARLIER, "ianh");
    const { store, created } = fakeStore({
      [broken]: object("c1", "fail", "2026-08-19T01:00:00.000Z"),
      [local]: localObject("c9", "2026-08-19T02:00:00.000Z"),
      [ROLLUP]: object("c2", "pass", "2026-08-20T01:00:00.000Z"),
    }, { [EARLIER]: [broken], [DAY]: [ROLLUP] });
    expect(
      await publish(["--bootstrap", "--days", "2"], {
        store,
        now: NOW,
        repository: {
          ...BAKERY,
          topology: suites,
        },
        previousManifest: noPrevious,
      }),
    ).toBe(0);
    const written = [...created.keys()].find((name) =>
      name.startsWith(statePrefix(STORE))
    )!;
    const state = parseAggregate(
      await gunzipToText(created.get(written)!),
      TEST_DIALS,
    )!
      .states[JSON.stringify(["unit", "memory", "space > writes"])]!;
    expect(state.mainCatches).toBe(1);
    expect(state.localCatches).toBe(0);
  });

  it("folds a day read raw before a later day read from its rollup", async () => {
    // The default branch broke the test on the earlier day, which has no
    // rollup, and the later day's rollup holds the fix. Folded after the
    // fix, the failure would wait for a pass that has already gone by.
    const EARLIER = "2026/08/19";
    const { store, created } = fakeStore({
      [CI(EARLIER, "1")]: object("c1", "fail", "2026-08-19T01:00:00.000Z"),
      [ROLLUP]: object("c2", "pass", "2026-08-20T01:00:00.000Z"),
    }, { [DAY]: [ROLLUP] });
    expect(
      await publish(["--bootstrap", "--days", "2"], {
        store,
        now: NOW,
        repository: {
          ...BAKERY,
          topology: suites,
        },
        previousManifest: noPrevious,
      }),
    ).toBe(0);
    const written = [...created.keys()].find((name) =>
      name.startsWith(statePrefix(STORE))
    )!;
    const state = parseAggregate(
      await gunzipToText(created.get(written)!),
      TEST_DIALS,
    )!
      .states[JSON.stringify(["unit", "memory", "space > writes"])]!;
    expect(state.mainCatches).toBe(1);
    expect(state.pendingMain).toEqual([]);
  });

  it("settles how every day is read before folding any of it", async () => {
    // A rollup the compactor writes while a long run is folding is left
    // for a later run, rather than taken for a day part way through.
    const EARLIER = "2026/08/19";
    const { store } = fakeStore({
      [CI(EARLIER, "1")]: object("c1", "fail", "2026-08-19T01:00:00.000Z"),
      [ROLLUP]: object("c2", "pass", "2026-08-20T01:00:00.000Z"),
    }, { [DAY]: [ROLLUP] });
    const happened: string[] = [];
    const watched: StoreAccess = {
      ...store,
      rollupShards: (day) => {
        happened.push(`asked ${day}`);
        return store.rollupShards(day);
      },
      read: (name) => {
        happened.push(`read ${name}`);
        return store.read(name);
      },
    };
    expect(
      await publish(["--bootstrap", "--days", "2"], {
        store: watched,
        now: NOW,
        repository: {
          ...BAKERY,
          topology: suites,
        },
        previousManifest: noPrevious,
      }),
    ).toBe(0);
    expect(happened).toEqual([
      `asked ${EARLIER}`,
      `asked ${DAY}`,
      `read ${CI(EARLIER, "1")}`,
      `read ${ROLLUP}`,
    ]);
  });

  it("still reads the local submissions of a settled day", async () => {
    // Rollups cover the continuous-integration area alone. A receipt
    // naming the day by itself would say the day is accounted for, and
    // the local submissions of that day — the evidence the score weighs
    // highest — would never be read.
    const local = LOCAL(DAY, "ianh");
    const { store } = fakeStore({
      [ROLLUP]: object("c3", "pass", "2026-08-20T03:00:00.000Z"),
      [local]: localObject("c4", "2026-08-20T04:00:00.000Z"),
    }, { [DAY]: [ROLLUP] });
    const read: string[] = [];
    const watched: StoreAccess = {
      ...store,
      read: (name) => {
        read.push(name);
        return store.read(name);
      },
    };
    expect(
      await publish(["--bootstrap", "--days", "1"], {
        store: watched,
        now: NOW,
        repository: {
          ...BAKERY,
          topology: suites,
        },
        previousManifest: noPrevious,
      }),
    )
      .toBe(0);
    expect(read).toContain(ROLLUP);
    expect(read).toContain(local);
  });

  /**
   * A day whose rollup is several shards, the last of which will not
   * read, over a store that also holds that day's raw objects. The
   * shards carry a run the raw objects do not, and name a file the raw
   * objects do not, so anything the fold kept from the shards that did
   * read shows up in what was published.
   */
  function withBrokenRollup() {
    const shards = Array.from(
      { length: SHARD_CHUNK + 1 },
      (_, index) =>
        `bakery/test-records/aggregated/v1/${DAY}/shard-${index}.ndjson`,
    );
    const objects: Record<string, string> = { ...seed() };
    for (const shard of shards) {
      objects[shard] = object(
        "c3",
        "pass",
        "2026-08-20T03:00:00.000Z",
        "main",
        UNIT,
      );
    }
    const { store, created } = fakeStore(objects, { [DAY]: shards });
    const broken: StoreAccess = {
      ...store,
      read: (name) =>
        name === shards.at(-1)
          ? Promise.reject(new Error("that shard is gone"))
          : store.read(name),
    };
    return { objects, broken, created };
  }

  it("reads a day from its raw objects when a shard will not read", async () => {
    // Ending the run would end every later one the same way: the store
    // holds create and nothing else, so the shard stays where it is and
    // the day is never recorded as folded. A rollup is a read
    // optimization and the day's raw objects are all still there, so the
    // day is read the long way instead.
    const { objects, broken, created } = withBrokenRollup();
    expect(
      await publish(["--bootstrap", "--days", "1"], {
        store: broken,
        now: NOW,
        repository: {
          ...BAKERY,
          topology: suites,
        },
        previousManifest: noPrevious,
      }),
    )
      .toBe(0);
    const stateName = [...created.keys()].find((name) =>
      name.includes("/state/")
    )!;
    const state = parseAggregate(
      await gunzipToText(created.get(stateName)!),
      TEST_DIALS,
    );
    const raw = [CI(DAY, "1"), CI(DAY, "2")];
    expect(state?.folded).toEqual(raw);
    // Left open rather than settled, so later runs read it the same way
    // rather than taking a rollup nothing read as accounted for.
    expect(state?.compacted).toEqual([]);
    // What the shards that did read carried reaches neither the scores
    // nor the files the next run seeds its surfaces from.
    const whole = new Fold(
      emptyAggregate("2026-08-20"),
      new AliasResolver([]),
      "2026-08-20",
      TEST_DIALS,
      "main",
    );
    await whole.addUnordered(
      ReadableStream.from(
        raw.map((name) => reportFromText(name, objects[name]!)),
      ),
    );
    expect(state?.states).toEqual(whole.finish().aggregate.states);
    expect(state?.files).toEqual({});
  });

  it("says which day it read the long way", async () => {
    const { broken } = withBrokenRollup();
    const said = await saying(
      () =>
        publish(["--bootstrap", "--days", "1"], {
          store: broken,
          now: NOW,
          repository: {
            ...BAKERY,
            topology: suites,
          },
          previousManifest: noPrevious,
        }),
      "warn",
    );
    expect(said).toContain("that shard is gone");
    expect(said).toContain(`reading ${DAY} from its raw objects instead`);
  });

  it("refuses to publish when a rollup fails after the fold took it", async () => {
    // The spool the fold reads the day into fails as it is released, which
    // is after the day is counted. Reading the day again from its raw
    // objects would count it twice, so the run ends instead.

    class UnreleasableSpool extends ObservationSpool {
      override [Symbol.dispose](): void {
        super[Symbol.dispose]();
        throw new Error("the spool would not release");
      }
    }
    const { store, created } = fakeStore({
      ...seed(),
      [ROLLUP]: object("c3", "pass", "2026-08-20T03:00:00.000Z"),
    }, { [DAY]: [ROLLUP] });
    const read: string[] = [];
    const recording: StoreAccess = {
      ...store,
      read: (name) => {
        read.push(name);
        return store.read(name);
      },
    };
    let code: number | undefined;
    const said = await saying(async () => {
      code = await publish(["--bootstrap", "--days", "1"], {
        store: recording,
        now: NOW,
        repository: {
          ...BAKERY,
          topology: suites,
        },
        previousManifest: noPrevious,
        observationSpool: () => new UnreleasableSpool(),
      });
    }, "warn");
    expect(code).toBe(1);
    expect(said).toContain(
      `reading the rollup of ${DAY} failed: Error: the spool would not release`,
    );
    expect(said).toContain("refusing to publish from part of the window");
    expect(said).not.toContain("from its raw objects instead");
    // The raw objects the seed holds are not read the long way.
    expect(read).toEqual([ROLLUP]);
    expect(created.size).toBe(0);
  });

  for (
    const { name, first, last } of [
      {
        name: "orders main runs across shard batches",
        first: object("c2", "pass", "2026-08-20T02:00:00.000Z"),
        last: object("c1", "fail", "2026-08-20T01:00:00.000Z"),
      },
      {
        name:
          "classifies same-commit disagreement across shard batches as a flake",
        first: object("c1", "fail", "2026-08-20T01:00:00.000Z", "feature"),
        last: object("c1", "pass", "2026-08-20T02:00:00.000Z", "feature"),
      },
    ]
  ) {
    it(name, async () => {
      const shards = Array.from(
        { length: SHARD_CHUNK + 1 },
        (_, index) =>
          `bakery/test-records/aggregated/v1/${DAY}/shard-${index}.ndjson`,
      );
      const objects = Object.fromEntries(shards.map((shard, index) => [
        shard,
        index === 0
          ? first
          : index === SHARD_CHUNK
          ? last
          : object(`skip-${index}`, "skip", "2026-08-20T01:30:00.000Z"),
      ]));
      const whole = new Fold(
        emptyAggregate("2026-08-20"),
        new AliasResolver([]),
        "2026-08-20",
        TEST_DIALS,
        "main",
      );
      await whole.addUnordered(
        ReadableStream.from(
          shards.map((shard) => reportFromText(shard, objects[shard]!)),
        ),
      );
      const { store, created } = fakeStore(objects, { [DAY]: shards });
      expect(
        await publish(["--bootstrap", "--days", "1"], {
          store,
          now: NOW,
          repository: {
            ...BAKERY,
            topology: suites,
          },
          previousManifest: noPrevious,
        }),
      )
        .toBe(0);
      const stateName = [...created.keys()].find((name) =>
        name.includes("/state/")
      )!;
      const state = parseAggregate(
        await gunzipToText(created.get(stateName)!),
        TEST_DIALS,
      );
      expect(state?.states).toEqual(whole.finish().aggregate.states);
      expect(state?.folded).toEqual(shards);
      expect(state?.compacted).toEqual([`ci\t${DAY}`]);
    });
  }

  it("consumes each batch before requesting the next shards", async () => {
    const shards = Array.from(
      { length: SHARD_CHUNK * 2 + 1 },
      (_, index) =>
        `bakery/test-records/aggregated/v1/${DAY}/shard-${index}.ndjson`,
    );
    const objects: Record<string, string> = { ...seed() };
    for (const shard of shards) {
      objects[shard] = object("c3", "fail", "2026-08-20T03:00:00.000Z");
    }
    const { store } = fakeStore(objects, { [DAY]: shards });
    const read: string[] = [];
    let live = 0;
    let peak = 0;
    const consumed = new Set<string>();
    const watched: StoreAccess = {
      ...store,
      read: async (name) => {
        expect(read.length - consumed.size).toBeLessThan(SHARD_CHUNK);
        read.push(name);
        live++;
        peak = Math.max(peak, live);
        try {
          const report = await store.read(name);
          return {
            ...report,
            reports: report.reports.map((group) => ({
              ...group,
              get records() {
                consumed.add(name);
                return group.records;
              },
            })),
          };
        } finally {
          live--;
        }
      },
    };
    expect(
      await publish(["--bootstrap", "--days", "1"], {
        store: watched,
        now: NOW,
        repository: {
          ...BAKERY,
          topology: suites,
        },
        previousManifest: noPrevious,
      }),
    )
      .toBe(0);
    expect(read).toEqual(shards);
    expect(peak).toBeLessThanOrEqual(SHARD_CHUNK);
  });
});

describe("publish() over an aggregate holding tests the tree has lost", () => {
  const NOW = new Date("2026-08-20T12:00:00.000Z");
  // Named through the store rather than written out, so that a spelled-out
  // path cannot drift from the one the publisher looks under.
  const STATE = stateObjectName("2026-08-19", "0", STORE);
  const DELETED = JSON.stringify(["unit", "memory", "space > erases"]);
  const SILENT = JSON.stringify(["unit", "memory", "space > unreported"]);

  /** An aggregate carrying two identities this topology cannot place. */
  function carrying(): string {
    return JSON.stringify({
      schema: MANIFEST_SCHEMA_VERSION,
      day: "2026-08-19",
      catchRule: NEW_REAL_TEST_FAILURE_RULE,
      folded: [],
      compacted: [],
      states: {
        // A test deleted long enough ago for every window to have passed
        // over it: no unit, and no run inside what a state still holds.
        [DELETED]: { ...emptyState(), mainCatches: 2 },
        // A test that runs and whose records never say which file it is
        // in: no unit either, and running all the same.
        [SILENT]: { ...emptyState(), runsByDay: { "2026-08-20": 3 } },
      },
      files: {
        [DELETED]: "runtime/memory/test/erase.test.ts",
        [SILENT]: "runtime/memory/test/unreported.test.ts",
      },
    });
  }

  it("stops carrying the deleted test and keeps the silent one", async () => {
    const { store, created } = fakeStore({ ...seed(), [STATE]: carrying() });
    expect(
      await publish(["--days", "1"], {
        store,
        now: NOW,
        repository: {
          ...BAKERY,
          topology: needsFile,
        },
        previousManifest: noPrevious,
      }),
    ).toBe(0);
    const written = [...created.keys()].find((name) =>
      name.includes("/state/")
    )!;
    const after = parseAggregate(
      await gunzipToText(created.get(written)!),
      TEST_DIALS,
    )!;
    expect(Object.keys(after.states)).not.toContain(DELETED);
    expect(Object.keys(after.files)).not.toContain(DELETED);
    // Nothing places this one either, and dropping it would throw away
    // the history of a test that is running right now.
    expect(Object.keys(after.states)).toContain(SILENT);
  });

  it("says which identities left the tree and which are still recording", async () => {
    const { store } = fakeStore({ ...seed(), [STATE]: carrying() });
    const said = await saying(() =>
      publish(["--days", "1"], {
        store,
        now: NOW,
        repository: {
          ...BAKERY,
          topology: needsFile,
        },
        previousManifest: noPrevious,
      })
    );
    expect(said).toContain("1 identities have left the tree");
    // The seeded runs record no file either, so they are unplaced and
    // running, which is the other half of what the count separates.
    expect(said).toContain(
      "no suite claims 2 identities the aggregate still carries",
    );
  });
});

describe("publish() over an aggregate holding a test renamed in its file", () => {
  const NOW = new Date("2026-08-20T12:00:00.000Z");
  const STATE = stateObjectName("2026-08-19", "0", STORE);
  const RENAMED = JSON.stringify(["unit", "memory", "space > erases"]);
  const FLAKY = JSON.stringify(["unit", "memory", "space > reads"]);
  const WRITES = JSON.stringify(["unit", "memory", "space > writes"]);

  /** A state that disagrees with itself in one run of every ten. */
  function flaky(...ordersOnMain: string[]): IdentityState {
    return {
      ...emptyState(),
      runsByDay: { "2026-08-19": 100 },
      failuresByDay: { "2026-08-19": 10 },
      flakesByDay: { "2026-08-19": 10 },
      ordersOnMain,
    };
  }

  /**
   * An aggregate carrying two flaky tests of one file, of which `main`
   * last recorded one a day before the other.
   */
  function carrying(renamed = flaky("2026-08-18")): string {
    return JSON.stringify({
      schema: MANIFEST_SCHEMA_VERSION,
      day: "2026-08-19",
      catchRule: NEW_REAL_TEST_FAILURE_RULE,
      folded: [],
      compacted: [],
      states: {
        [RENAMED]: renamed,
        [FLAKY]: flaky("2026-08-18", "2026-08-19"),
      },
      files: { [RENAMED]: UNIT, [FLAKY]: UNIT },
    });
  }

  /** One run of `main` in today's order recording a test of the file. */
  function seeded(commit: string, at: string, name: string): string {
    return buildObjectBody(
      { ...ciContext(`report-${commit}`, commit, at), shuffleSeed: 20260820 },
      [{
        line: "record",
        test: { k: "unit", s: "memory", n: name },
        outcome: "pass",
        durationMs: 40,
        file: UNIT,
      }],
    );
  }

  /** `main` running the file today, which no longer holds the first. */
  function today(renamed?: IdentityState): Record<string, string> {
    return {
      [STATE]: carrying(renamed),
      [CI(DAY, "1")]: seeded(
        "c1",
        "2026-08-20T01:00:00.000Z",
        "space > writes",
      ),
      [CI(DAY, "2")]: seeded("c2", "2026-08-20T02:00:00.000Z", "space > reads"),
    };
  }

  it("lists and withholds the flaky test main runs, not the renamed one", async () => {
    const { store, created } = fakeStore(today());
    expect(
      await publish(["--days", "1"], {
        store,
        now: NOW,
        repository: {
          ...BAKERY,
          topology: needsFile,
        },
        previousManifest: noPrevious,
      }),
    ).toBe(0);
    const manifest = await publishedManifest(created);
    expect(manifest.entries.map((entry) => testIdentityKey(entry.test)))
      .toEqual([FLAKY, WRITES]);
    expect(manifest.withheld.map((entry) => testIdentityKey(entry.test)))
      .toEqual([FLAKY]);
    // Its history is kept: a branch ran it inside the window, and `main`
    // running it again is what brings it back.
    const written = [...created.keys()].find((name) =>
      name.includes("/state/")
    )!;
    const after = parseAggregate(
      await gunzipToText(created.get(written)!),
      TEST_DIALS,
    )!;
    expect(after.states[RENAMED]!.flakesByDay).toEqual({ "2026-08-19": 10 });
  });

  it("says how many tests the default branch has stopped recording", async () => {
    const { store } = fakeStore(today());
    const said = await saying(() =>
      publish(["--days", "1"], {
        store,
        now: NOW,
        repository: {
          ...BAKERY,
          topology: needsFile,
        },
        previousManifest: noPrevious,
      })
    );
    expect(said).toContain(
      "the default branch has stopped recording 1 identities",
    );
    expect(said).toContain("unit:memory 1");
  });

  it("drops the renamed test once nothing records it, and counts it once", async () => {
    const { store, created } = fakeStore(
      today({ ...emptyState(), ordersOnMain: ["2026-08-18"] }),
    );
    const said = await saying(() =>
      publish(["--days", "1"], {
        store,
        now: NOW,
        repository: {
          ...BAKERY,
          topology: needsFile,
        },
        previousManifest: noPrevious,
      })
    );
    expect(said).toContain("1 identities have left the tree");
    expect(said).not.toMatch(
      /the default branch has stopped recording \d+ identities/,
    );
    const written = [...created.keys()].find((name) =>
      name.includes("/state/")
    )!;
    const after = parseAggregate(
      await gunzipToText(created.get(written)!),
      TEST_DIALS,
    )!;
    expect(Object.keys(after.states)).not.toContain(RENAMED);
    expect(Object.keys(after.states)).toContain(FLAKY);
  });
});

describe("publish() over a topology two suites read the same way", () => {
  const NOW = new Date("2026-08-20T12:00:00.000Z");

  it("names the identities neither suite can be given", async () => {
    // Placing one either way would put the work in whichever suite came
    // first, so the publisher holds them out and says how many. The
    // count is apart from the tests that have left because the tree
    // holds these twice over rather than not at all.
    const { store, created } = fakeStore(seed());
    const said = await saying(() =>
      publish(["--bootstrap", "--days", "1"], {
        store,
        now: NOW,
        repository: {
          ...BAKERY,
          topology: twoSuites,
        },
        previousManifest: noPrevious,
      })
    );
    expect(said).toContain("1 identities are claimed by more than one suite");
    expect(said).toContain("unit:memory 1");
    // Held out of the manifest rather than placed under one of them.
    const manifest = await publishedManifest(created);
    expect(manifest.entries).toEqual([]);
  });
});

describe("publish() over an aggregate it cannot make sense of", () => {
  const NOW = new Date("2026-08-20T12:00:00.000Z");

  it("refuses rather than starting again from nothing", async () => {
    const { store, created } = fakeStore(seed());
    await publish(["--bootstrap", "--days", "1"], {
      store,
      now: NOW,
      repository: {
        ...BAKERY,
        topology: suites,
      },
      previousManifest: noPrevious,
    });
    const state = [...created.keys()].find((name) => name.includes("/state/"))!;
    const after = created.size;
    const broken: StoreAccess = {
      ...store,
      readBytes: (name) =>
        name === state
          ? Promise.resolve(new Blob(['{"schema":1,"nonsense":true}']).stream())
          : store.readBytes(name),
    };
    expect(
      await publish(["--days", "1"], {
        store: broken,
        now: NOW,
        repository: {
          ...BAKERY,
          topology: suites,
        },
        previousManifest: noPrevious,
      }),
    )
      .toBe(1);
    expect(created.size).toBe(after);
  });
});

describe("publish() over a state written further ahead than it reads", () => {
  // Nothing but the publisher creates a state, and it creates one only
  // where it folded, so a newest state it cannot read is one every later
  // run comes to in the same condition. These turn on whether such a
  // state stops the publisher or is passed over for the one behind it.

  const NOW = new Date("2026-08-20T12:00:00.000Z");
  const KEPT = JSON.stringify(["unit", "memory", "space > writes"]);
  const AHEAD = MANIFEST_SCHEMA_VERSION + 1;

  /**
   * A state carrying one identity's new real test failures, in the shape
   * given.
   */
  function carrying(schema: number, day: string): string {
    return JSON.stringify({
      schema,
      day,
      catchRule: NEW_REAL_TEST_FAILURE_RULE,
      folded: [],
      compacted: [],
      states: {
        [KEPT]: {
          ...emptyState(),
          newRealTestFailureDays: {
            [day]: { local: 0, pr: 0, main: 2, sources: ["main"] },
          },
        },
      },
      files: { [KEPT]: "runtime/memory/test/space.test.ts" },
    });
  }

  it("folds onto the newest state behind it and keeps its new real test failures", async () => {
    const behind = stateObjectName("2026-08-20", "0", STORE);
    const over = stateObjectName("2026-08-20", "1", STORE);
    const { store, created } = fakeStore({
      ...seed(),
      [behind]: carrying(MANIFEST_SCHEMA_VERSION, "2026-08-20"),
      [over]: carrying(AHEAD, "2026-08-20"),
    });
    // The two lines the recovery procedure reads a run's log for: which
    // state it could not use, and which it took instead.
    const said = await saying(() =>
      publish(["--days", "1"], {
        store,
        now: NOW,
        repository: {
          ...BAKERY,
          topology: suites,
        },
        previousManifest: noPrevious,
      })
    );
    expect(said).toContain(`passing over ${over}: it is written in shape`);
    expect(said).toContain(`folding onto ${behind}`);
    const entry = (await publishedManifest(created)).entries.find((one) =>
      testIdentityKey(one.test) === KEPT
    );
    // Two new real test failures on main stood in the state that was folded
    // onto, and the window holds one more. A run that had lost that state would
    // carry the window's alone, and one that folded the window twice would
    // carry four.
    expect(entry?.inputs.catches).toBe(
      TEST_DIALS.NEW_REAL_TEST_FAILURE_WEIGHT_MAIN * 3,
    );
  });

  it("names both shapes and what to deploy when nothing behind it reads", async () => {
    const { store, created } = fakeStore({
      ...seed(),
      [stateObjectName("2026-08-20", "1", STORE)]: carrying(
        AHEAD,
        "2026-08-20",
      ),
    });
    const said = await saying(
      () =>
        publish(["--days", "1"], {
          store,
          now: NOW,
          repository: {
            ...BAKERY,
            topology: suites,
          },
          previousManifest: noPrevious,
        }),
      "warn",
    );
    expect(said).toContain(
      `it is written in shape ${AHEAD}, and this publisher reads shape ` +
        `${MANIFEST_SCHEMA_VERSION}`,
    );
    expect(said).toContain(
      `deploy a publisher that reads shape ${AHEAD} or above`,
    );
    // A bootstrap stops at a state written further ahead too, rather than
    // starting from nothing past it, and the refusal says so.
    expect(said).toContain(
      "a bootstrap reads every stored state, of any day, and refuses where " +
        "one reads or one is written in a shape from further ahead",
    );
    expect(created.size).toBe(0);
  });

  it("passes over a body that arrived and is not JSON at all", async () => {
    // A truncated or half-written body is the other way a stored state
    // is one no publisher will ever read, beside a shape from further
    // ahead, and nothing can replace it under create-only credentials.
    const garbage = stateObjectName("2026-08-20", "1", STORE);
    const { store, created } = fakeStore({
      ...seed(),
      [stateObjectName("2026-08-20", "0", STORE)]: carrying(
        MANIFEST_SCHEMA_VERSION,
        "2026-08-20",
      ),
      [garbage]: "{not json at all",
    });
    const said = await saying(() =>
      publish(["--days", "1"], {
        store,
        now: NOW,
        repository: {
          ...BAKERY,
          topology: suites,
        },
        previousManifest: noPrevious,
      })
    );
    expect(said).toContain(
      `passing over ${garbage}: it is not an aggregate this publisher`,
    );
    const entry = (await publishedManifest(created)).entries.find((one) =>
      testIdentityKey(one.test) === KEPT
    );
    expect(entry?.inputs.catches).toBe(
      TEST_DIALS.NEW_REAL_TEST_FAILURE_WEIGHT_MAIN * 3,
    );
  });

  it("refuses a state the store names and will not give", async () => {
    // A read that does not arrive says nothing about the object, so the
    // state behind it is not taken in its place: the run that did so
    // would write a state superseding the one it skipped.
    const missing = stateObjectName("2026-08-20", "1", STORE);
    const { store, created } = fakeStore({
      ...seed(),
      [stateObjectName("2026-08-20", "0", STORE)]: carrying(
        MANIFEST_SCHEMA_VERSION,
        "2026-08-20",
      ),
      [missing]: carrying(MANIFEST_SCHEMA_VERSION, "2026-08-20"),
    });
    const failures = [
      () => Promise.reject(new Error("HTTP 503")),
      // A body that stops arriving says nothing about the object either.
      () =>
        Promise.resolve(ReadableStream.from((function* () {
          yield new TextEncoder().encode('{"schema":');
          throw new TypeError("the connection was lost");
        })())),
    ];
    for (const failing of failures) {
      const refusing: StoreAccess = {
        ...store,
        readBytes: (name) =>
          name === missing ? failing() : store.readBytes(name),
      };
      const said = await saying(
        () =>
          publish(["--days", "1"], {
            store: refusing,
            now: NOW,
            repository: {
              ...BAKERY,
              topology: suites,
            },
            previousManifest: noPrevious,
          }),
        "warn",
      );
      expect(said).toContain(`reading ${missing} failed`);
      expect(created.size).toBe(0);
    }
  });

  it("reads an area holding no state object as a first run", async () => {
    // An object under the prefix named some other way is not one of the
    // publisher's states, so it is neither read as an aggregate nor
    // counted as evidence that one is stored.
    const { store, created } = fakeStore({
      ...seed(),
      [`${statePrefix(STORE)}/notes.json.gz`]: "{}",
    });
    const said = await saying(
      () =>
        publish(["--days", "1"], {
          store,
          now: NOW,
          repository: {
            ...BAKERY,
            topology: suites,
          },
          previousManifest: noPrevious,
        }),
      "warn",
    );
    expect(said).toContain("no aggregate exists yet");
    expect(said).not.toContain("notes.json.gz");
    expect(created.size).toBe(0);
  });

  it("refuses a state from before the days it reads", async () => {
    const { store, created } = fakeStore({
      ...seed(),
      [stateObjectName("2026-08-18", "0", STORE)]: carrying(
        MANIFEST_SCHEMA_VERSION,
        "2026-08-18",
      ),
      [stateObjectName("2026-08-20", "1", STORE)]: carrying(
        AHEAD,
        "2026-08-20",
      ),
    });
    const said = await saying(
      () =>
        publish(["--days", "1"], {
          store,
          now: NOW,
          repository: {
            ...BAKERY,
            topology: suites,
          },
          previousManifest: noPrevious,
        }),
      "warn",
    );
    expect(said).toContain(
      "named for days before 2026-08-20, which is the first day this run " +
        "reads",
    );
    expect(created.size).toBe(0);
  });

  it("reaches that state once the window reads its day", async () => {
    const { store, created } = fakeStore({
      ...seed(),
      [stateObjectName("2026-08-18", "0", STORE)]: carrying(
        MANIFEST_SCHEMA_VERSION,
        "2026-08-18",
      ),
      [stateObjectName("2026-08-20", "1", STORE)]: carrying(
        AHEAD,
        "2026-08-20",
      ),
    });
    expect(
      await publish(["--days", "3"], {
        store,
        now: NOW,
        repository: {
          ...BAKERY,
          topology: suites,
        },
        previousManifest: noPrevious,
      }),
    )
      .toBe(0);
    const entry = (await publishedManifest(created)).entries.find((one) =>
      testIdentityKey(one.test) === KEPT
    );
    // The state named for a day the wider window reaches carried two of
    // these, and the window carries the third.
    expect(entry?.inputs.catches).toBe(
      TEST_DIALS.NEW_REAL_TEST_FAILURE_WEIGHT_MAIN * 3,
    );
  });
});

describe("publish() --bootstrap over a store that holds a state", () => {
  // A bootstrap starts from nothing, and a test's new real test failures
  // accumulate over unbounded history that no window of records rebuilds. These
  // turn on where it may do that.

  const NOW = new Date("2026-08-20T12:00:00.000Z");
  const KEPT = JSON.stringify(["unit", "memory", "space > writes"]);

  /** A state whose one identity has had three new real test failures. */
  function holding(schema = MANIFEST_SCHEMA_VERSION, day = "2026-08-20") {
    return JSON.stringify({
      schema,
      day,
      catchRule: NEW_REAL_TEST_FAILURE_RULE,
      folded: [],
      compacted: [],
      states: {
        [KEPT]: {
          ...emptyState(),
          mainCatches: 3,
          lastCatch: day,
          newRealTestFailureDays: {
            [day]: { local: 0, pr: 0, main: 3, sources: ["main"] },
          },
        },
      },
      files: { [KEPT]: UNIT },
    });
  }

  it("refuses over a state it can read, and says how to fold onto it", async () => {
    const { store, created } = fakeStore({
      ...seed(),
      [stateObjectName("2026-08-20", "0", STORE)]: holding(),
    });
    const said = await saying(
      () =>
        publish(["--bootstrap", "--days", "1"], {
          store,
          now: NOW,
          repository: {
            ...BAKERY,
            topology: suites,
          },
          previousManifest: noPrevious,
        }),
      "warn",
    );
    expect(said).toContain(
      `${stateObjectName("2026-08-20", "0", STORE)} is an aggregate this ` +
        "publisher can read",
    );
    expect(said).toContain("Run without --bootstrap to fold onto it.");
    expect(created.size).toBe(0);
  });

  it("names no window for the newest state, which every run reads", async () => {
    const { store, created } = fakeStore({
      ...seed(),
      [stateObjectName("2026-08-05", "0", STORE)]: holding(
        MANIFEST_SCHEMA_VERSION,
        "2026-08-05",
      ),
    });
    const said = await saying(
      () =>
        publish(["--bootstrap", "--days", "1"], {
          store,
          now: NOW,
          repository: {
            ...BAKERY,
            topology: suites,
          },
          previousManifest: noPrevious,
        }),
      "warn",
    );
    expect(said).toContain("Run without --bootstrap to fold onto it.");
    expect(said).not.toContain("--days 16");
    expect(created.size).toBe(0);
  });

  it("refuses over a readable state of any day, past every one it cannot read", async () => {
    // The incremental walk stops at the first day it reads; a bootstrap
    // looks at every state, and names the window that reaches this one.
    const { store, created } = fakeStore({
      ...seed(),
      [stateObjectName("2026-08-05", "0", STORE)]: holding(
        MANIFEST_SCHEMA_VERSION,
        "2026-08-05",
      ),
      [stateObjectName("2026-08-20", "1", STORE)]: "{not json at all",
    });
    const said = await saying(
      () =>
        publish(["--bootstrap", "--days", "1"], {
          store,
          now: NOW,
          repository: {
            ...BAKERY,
            topology: suites,
          },
          previousManifest: noPrevious,
        }),
      "warn",
    );
    expect(said).toContain("with --days 16 to reach it");
    expect(created.size).toBe(0);
    // And the window it names is one an incremental run folds onto it
    // with, keeping the three new real test failures it holds.
    expect(
      await publish(["--days", "16"], {
        store,
        now: NOW,
        repository: {
          ...BAKERY,
          topology: suites,
        },
        previousManifest: noPrevious,
      }),
    )
      .toBe(0);
    const entry = (await publishedManifest(created)).entries.find((one) =>
      testIdentityKey(one.test) === KEPT
    );
    expect(entry?.inputs.catches).toBe(
      TEST_DIALS.NEW_REAL_TEST_FAILURE_WEIGHT_MAIN * 4,
    );
  });

  it("starts from nothing where no state any publisher can read is stored", async () => {
    const { store, created } = fakeStore({
      ...seed(),
      [stateObjectName("2026-08-20", "1", STORE)]: "{not json at all",
    });
    const said = await saying(() =>
      publish(["--bootstrap", "--days", "1"], {
        store,
        now: NOW,
        repository: {
          ...BAKERY,
          topology: suites,
        },
        previousManifest: noPrevious,
      })
    );
    expect(said).toContain("no stored aggregate can be read by any publisher");
    expect((await publishedManifest(created)).entries[0]!.inputs.catches)
      .toBe(TEST_DIALS.NEW_REAL_TEST_FAILURE_WEIGHT_MAIN);
  });

  it("refuses where the only states are written further ahead", async () => {
    // Those are history a publisher reads once it is deployed, and
    // starting from nothing past them would throw it away.
    const { store, created } = fakeStore({
      ...seed(),
      [stateObjectName("2026-08-20", "1", STORE)]: holding(
        MANIFEST_SCHEMA_VERSION + 1,
      ),
    });
    const said = await saying(
      () =>
        publish(["--bootstrap", "--days", "1"], {
          store,
          now: NOW,
          repository: {
            ...BAKERY,
            topology: suites,
          },
          previousManifest: noPrevious,
        }),
      "warn",
    );
    expect(said).toContain("deploy a publisher that reads shape");
    expect(created.size).toBe(0);
  });

  it("refuses where a state will not arrive", async () => {
    const { store, created } = fakeStore({
      ...seed(),
      [stateObjectName("2026-08-20", "0", STORE)]: holding(),
    });
    const refusing: StoreAccess = {
      ...store,
      readBytes: () => Promise.reject(new Error("HTTP 503")),
    };
    expect(
      await publish(["--bootstrap", "--days", "1"], {
        store: refusing,
        now: NOW,
        repository: {
          ...BAKERY,
          topology: suites,
        },
        previousManifest: noPrevious,
      }),
    ).toBe(1);
    expect(created.size).toBe(0);
  });
});

describe("publish() over days it has read and closed", () => {
  const FIRST = "2026/08/10";

  /** A failure on the tenth and its fix, then today's two runs. */
  function store() {
    return fakeStore({
      ...seed(),
      [CI(FIRST, "8")]: object("c8", "fail", "2026-08-10T01:00:00.000Z"),
      [CI(FIRST, "9")]: object("c9", "pass", "2026-08-10T02:00:00.000Z"),
    });
  }

  /** The newest state a run created, read back. */
  async function newestState(created: Map<string, Uint8Array>) {
    const name = [...created.keys()].filter((one) => one.includes("/state/"))
      .sort().at(-1)!;
    return parseAggregate(
      await gunzipToText(created.get(name)!),
      TEST_DIALS,
    )!;
  }

  it("keeps the names of a week of objects and of the first day", async () => {
    const { store: held, created } = store();
    expect(
      await publish(["--bootstrap", "--days", "11"], {
        store: held,
        now: new Date("2026-08-20T12:00:00.000Z"),
        repository: {
          ...BAKERY,
          topology: suites,
        },
        previousManifest: noPrevious,
      }),
    ).toBe(0);
    const state = await newestState(created);
    expect(state.closed).toBe("2026/08/13");
    expect(state.folded).toEqual([
      CI(FIRST, "8"),
      CI(FIRST, "9"),
      CI(DAY, "1"),
      CI(DAY, "2"),
    ]);
  });

  it("counts a closed day once, however wide a later window is", async () => {
    const { store: held, created } = store();
    await publish(["--bootstrap", "--days", "11"], {
      store: held,
      now: new Date("2026-08-20T12:00:00.000Z"),
      repository: {
        ...BAKERY,
        topology: suites,
      },
      previousManifest: noPrevious,
    });
    const once = (await publishedManifest(created)).entries[0]!.inputs.catches;
    expect(once).toBe(TEST_DIALS.NEW_REAL_TEST_FAILURE_WEIGHT_MAIN * 2);
    expect(
      await publish(["--days", "20"], {
        store: held,
        now: new Date("2026-08-20T13:00:00.000Z"),
        repository: {
          ...BAKERY,
          topology: suites,
        },
        previousManifest: noPrevious,
      }),
    ).toBe(0);
    const manifest = await newestPublished(created);
    expect(manifest.entries[0]!.inputs.catches).toBe(once);
  });

  it("reads what arrived on the last day it read after that run", async () => {
    const objects: Record<string, string> = {
      [CI(FIRST, "8")]: object("c8", "fail", "2026-08-10T01:00:00.000Z"),
    };
    const { store: held, created } = fakeStore(objects);
    await publish(["--bootstrap", "--days", "1"], {
      store: held,
      now: new Date("2026-08-10T01:30:00.000Z"),
      repository: {
        ...BAKERY,
        topology: suites,
      },
      previousManifest: noPrevious,
    });
    // The fix of the tenth's breakage lands after the run that read the
    // tenth, and the next run comes three days later.
    objects[CI(FIRST, "9")] = object("c9", "pass", "2026-08-10T02:00:00.000Z");
    expect(
      await publish([], {
        store: held,
        now: new Date("2026-08-13T12:00:00.000Z"),
        repository: {
          ...BAKERY,
          topology: suites,
        },
        previousManifest: noPrevious,
      }),
    ).toBe(0);
    const manifest = await newestPublished(created);
    expect(manifest.entries[0]!.inputs.catches).toBe(
      TEST_DIALS.NEW_REAL_TEST_FAILURE_WEIGHT_MAIN,
    );
  });

  it("reads from the last day the aggregate read, however far back", async () => {
    // A publisher stopped for nine days catches up on the run after, so no
    // day is left unread behind the days it folds.
    const { store: held, created } = store();
    await publish(["--bootstrap", "--days", "1"], {
      store: held,
      now: new Date("2026-08-10T12:00:00.000Z"),
      repository: {
        ...BAKERY,
        topology: suites,
      },
      previousManifest: noPrevious,
    });
    const said = await saying(() =>
      publish([], {
        store: held,
        now: new Date("2026-08-20T12:00:00.000Z"),
        repository: {
          ...BAKERY,
          topology: suites,
        },
        previousManifest: noPrevious,
      })
    );
    expect(said).toContain(
      "reading from 2026/08/10, the last day the aggregate read",
    );
    expect((await newestState(created)).closed).toBe("2026/08/13");
    // The tenth's new real test failure and the twentieth's, each once.
    expect((await newestPublished(created)).entries[0]!.inputs.catches)
      .toBe(TEST_DIALS.NEW_REAL_TEST_FAILURE_WEIGHT_MAIN * 2);
  });

  it("widens a window somebody asked for to the last day the aggregate read", async () => {
    // A narrower window would leave days unread behind the ones it
    // folds, which a later run could fold only after them.
    const { store: held, created } = store();
    await publish(["--bootstrap", "--days", "1"], {
      store: held,
      now: new Date("2026-08-10T12:00:00.000Z"),
      repository: {
        ...BAKERY,
        topology: suites,
      },
      previousManifest: noPrevious,
    });
    await publish(["--days", "1"], {
      store: held,
      now: new Date("2026-08-20T12:00:00.000Z"),
      repository: {
        ...BAKERY,
        topology: suites,
      },
      previousManifest: noPrevious,
    });
    expect((await newestState(created)).closed).toBe("2026/08/13");
  });

  it("folds no object that arrives late for a day before its window", async () => {
    // Folded after the days that follow it, a late pass would end a
    // breakage that began after it and be credited with the fix.
    const objects: Record<string, string> = {
      [CI("2026/08/12", "1")]: object("c0", "pass", "2026-08-12T01:00:00.000Z"),
    };
    const { store: held, created } = fakeStore(objects);
    await publish(["--bootstrap", "--days", "1"], {
      store: held,
      now: new Date("2026-08-12T12:00:00.000Z"),
      repository: {
        ...BAKERY,
        topology: suites,
      },
      previousManifest: noPrevious,
    });
    objects[CI("2026/08/15", "1")] = object(
      "c2",
      "fail",
      "2026-08-15T01:00:00.000Z",
    );
    await publish([], {
      store: held,
      now: new Date("2026-08-15T12:00:00.000Z"),
      repository: {
        ...BAKERY,
        topology: suites,
      },
      previousManifest: noPrevious,
    });
    objects[CI("2026/08/12", "2")] = object(
      "c1",
      "pass",
      "2026-08-12T02:00:00.000Z",
    );
    await publish([], {
      store: held,
      now: new Date("2026-08-16T12:00:00.000Z"),
      repository: {
        ...BAKERY,
        topology: suites,
      },
      previousManifest: noPrevious,
    });
    expect((await newestPublished(created)).entries[0]!.inputs.catches)
      .toBe(0);
  });
});

describe("publish() over an aggregate other new real test failure rules credited", () => {
  const NOW = new Date("2026-08-20T12:00:00.000Z");
  const STATE = stateObjectName("2026-08-19", "0", STORE);
  const KEPT = JSON.stringify(["unit", "memory", "space > writes"]);
  const EARLY = "2026/08/18";

  /**
   * The store a state that folded the two runs of an earlier day stands
   * in: a failure on the default branch, then its fix. The state holds
   * more new real test failures than those runs give, which is what a
   * state credited under other rules looks like to the rules in force.
   */
  /** A state with five new real test failures, on the earlier day. */
  function fiveOnMain(): IdentityState {
    return {
      ...emptyState(),
      newRealTestFailureDays: {
        "2026-08-18": { local: 0, pr: 0, main: 5, sources: ["main"] },
      },
    };
  }

  function storeWith(catchRule?: number) {
    return fakeStore({
      ...seed(),
      [CI(EARLY, "1")]: object("e1", "fail", "2026-08-18T01:00:00.000Z"),
      [CI(EARLY, "2")]: object("e2", "pass", "2026-08-18T02:00:00.000Z"),
      [STATE]: JSON.stringify({
        schema: MANIFEST_SCHEMA_VERSION,
        day: "2026-08-19",
        ...(catchRule === undefined ? {} : { catchRule }),
        folded: [CI(EARLY, "1"), CI(EARLY, "2")],
        compacted: [],
        states: { [KEPT]: fiveOnMain() },
        files: {},
      }),
    });
  }

  async function newRealTestFailuresOf(created: Map<string, Uint8Array>) {
    return (await publishedManifest(created)).entries.find((one) =>
      testIdentityKey(one.test) === KEPT
    )?.inputs.catches;
  }

  it("folds again from the first day an aggregate holds, though that day is closed", async () => {
    const { store, created } = fakeStore({
      ...seed(),
      [CI(EARLY, "1")]: object("e1", "fail", "2026-08-18T01:00:00.000Z"),
      [CI(EARLY, "2")]: object("e2", "pass", "2026-08-18T02:00:00.000Z"),
      [STATE]: JSON.stringify({
        schema: MANIFEST_SCHEMA_VERSION,
        day: "2026-08-19",
        closed: "2026/08/18",
        folded: [CI(EARLY, "1")],
        compacted: [],
        states: { [KEPT]: fiveOnMain() },
        files: {},
      }),
    });
    const said = await saying(() =>
      publish(["--days", "1"], {
        store,
        now: NOW,
        repository: {
          ...BAKERY,
          topology: suites,
        },
        previousManifest: noPrevious,
      })
    );
    expect(said).toContain("so this run folds every day from 2026-08-18 again");
    expect(await newRealTestFailuresOf(created)).toBe(
      TEST_DIALS.NEW_REAL_TEST_FAILURE_WEIGHT_MAIN * 2,
    );
  });

  it("folds every day the aggregate holds again", async () => {
    const { store, created } = storeWith();
    const said = await saying(() =>
      publish(["--days", "1"], {
        store,
        now: NOW,
        repository: {
          ...BAKERY,
          topology: suites,
        },
        previousManifest: noPrevious,
      })
    );
    expect(said).toContain(
      `${STATE} credited its new real test failures under other rules, ` +
        `so this run folds every day from 2026-08-18 again`,
    );
    // One new real test failure from the earlier day and one from the
    // window, and none of the five the state held.
    expect(await newRealTestFailuresOf(created)).toBe(
      TEST_DIALS.NEW_REAL_TEST_FAILURE_WEIGHT_MAIN * 2,
    );
    const written = [...created.keys()].find((name) =>
      name.startsWith(statePrefix(STORE))
    )!;
    const after = parseAggregate(
      await gunzipToText(created.get(written)!),
      TEST_DIALS,
    )!;
    expect(after.catchRule).toBe(NEW_REAL_TEST_FAILURE_RULE);
    expect(after.folded).toContain(CI(EARLY, "1"));
  });

  it("folds onto an aggregate the rules in force credited", async () => {
    const { store, created } = storeWith(NEW_REAL_TEST_FAILURE_RULE);
    const said = await saying(() =>
      publish(["--days", "1"], {
        store,
        now: NOW,
        repository: {
          ...BAKERY,
          topology: suites,
        },
        previousManifest: noPrevious,
      })
    );
    expect(said).not.toContain(
      "credited its new real test failures under other rules",
    );
    expect(await newRealTestFailuresOf(created)).toBe(
      TEST_DIALS.NEW_REAL_TEST_FAILURE_WEIGHT_MAIN * 6,
    );
  });
});

describe("publish() over a store that answers badly", () => {
  const NOW = new Date("2026-08-20T12:00:00.000Z");

  it("refuses when the aggregate object will not read", async () => {
    const { store, created } = fakeStore(seed());
    await publish(["--bootstrap", "--days", "1"], {
      store,
      now: NOW,
      repository: {
        ...BAKERY,
        topology: suites,
      },
      previousManifest: noPrevious,
    });
    const after = created.size;
    const broken: StoreAccess = {
      ...store,
      readBytes: () => Promise.reject(new Error("that object is gone")),
    };
    expect(
      await publish(["--days", "1"], {
        store: broken,
        now: NOW,
        repository: {
          ...BAKERY,
          topology: suites,
        },
        previousManifest: noPrevious,
      }),
    )
      .toBe(1);
    expect(created.size).toBe(after);
  });

  /**
   * Publishes once, then again over a store whose listings of the areas
   * `unlisted` names fail, and returns the second run's code, what it
   * warned, and whether it created anything.
   */
  async function unlisting(unlisted: (prefix: string) => boolean) {
    const { store, created } = fakeStore(seed());
    await publish(["--bootstrap", "--days", "1"], {
      store,
      now: NOW,
      repository: {
        ...BAKERY,
        topology: suites,
      },
      previousManifest: noPrevious,
    });
    const after = created.size;
    const broken: StoreAccess = {
      ...store,
      list: (prefix) =>
        unlisted(prefix)
          ? Promise.reject(new Error("the store is unreachable"))
          : store.list(prefix),
    };
    let code: number | undefined;
    const warned = await saying(async () => {
      code = await publish(["--days", "1"], {
        store: broken,
        now: NOW,
        repository: {
          ...BAKERY,
          topology: suites,
        },
        previousManifest: noPrevious,
      });
    }, "warn");
    return { code, warned, createdAny: created.size !== after };
  }

  it("refuses when the submissions cannot be listed", async () => {
    const { code, warned, createdAny } = await unlisting((prefix) =>
      prefix.startsWith(`${ciSubmissionsPrefix(STORE)}/`)
    );
    expect(code).toBe(1);
    expect(warned).toContain(
      "listing the submissions failed: Error: the store is unreachable",
    );
    expect(warned).toContain("refusing to publish from part of the window");
    expect(createdAny).toBe(false);
  });

  it("refuses when the local submissions cannot be listed", async () => {
    const { code, warned, createdAny } = await unlisting((prefix) =>
      prefix.includes("/submissions/local/")
    );
    expect(code).toBe(1);
    expect(warned).toContain(
      "listing the submissions failed: Error: the store is unreachable",
    );
    expect(createdAny).toBe(false);
  });
});

describe("publish() over a test the alias file has renamed", () => {
  const OLD = { k: "unit", s: "memory", n: "space > writes" };
  const NEW = { k: "unit", s: "memory", n: "space > records a write" };
  const renamed = () =>
    Promise.resolve(
      new AliasResolver([{ date: "2026-08-21", from: OLD, to: NEW }]),
    );

  it("moves the history the aggregate holds under the old name, and says so", async () => {
    const { store, created } = fakeStore(seed());
    await publish(["--bootstrap", "--days", "1"], {
      store,
      now: new Date("2026-08-20T12:00:00.000Z"),
      repository: {
        ...BAKERY,
        topology: suites,
      },
      previousManifest: noPrevious,
    });
    const said = await saying(() =>
      publish(["--days", "1"], {
        store,
        now: new Date("2026-08-21T12:00:00.000Z"),
        repository: {
          ...BAKERY,
          topology: suites,
        },
        previousManifest: noPrevious,
        aliases: renamed,
      })
    );
    expect(said).toContain(
      "moved the history of 1 identities to the names the alias file gives " +
        "them",
    );
    expect((await newestPublished(created)).entries.map(({ test }) => test))
      .toEqual([NEW]);
  });

  it("reads the records themselves under the new name, and moves no history", async () => {
    const { store, created } = fakeStore(seed());
    let code: number | undefined;
    const said = await saying(async () => {
      code = await publish(["--bootstrap", "--days", "1"], {
        store,
        now: new Date("2026-08-20T12:00:00.000Z"),
        repository: {
          ...BAKERY,
          topology: suites,
        },
        previousManifest: noPrevious,
        aliases: renamed,
      });
    });
    expect(code).toBe(0);
    expect(said).not.toContain("moved the history");
    expect((await publishedManifest(created)).entries.map(({ test }) => test))
      .toEqual([NEW]);
  });

  describe("read from the working tree at the root it is given", () => {
    /** A bootstrap over the seeded store, from the tree at `root`. */
    async function fromTree(root: string) {
      const { store, created } = fakeStore(seed());
      const asked: string[] = [];
      let code: number | undefined;
      await saying(async () => {
        code = await main(["--bootstrap", "--days", "1"], {
          store,
          root,
          now: new Date("2026-08-20T12:00:00.000Z"),
          repository: {
            ...BAKERY,
            topology: (at) => {
              asked.push(at);
              return suites();
            },
          },
          checkout: () => Promise.resolve("c".repeat(40)),
          previousManifest: noPrevious,
        });
      });
      return { code, created, asked };
    }

    it("names the test as the tree's alias directory does, and reads its suites there", async () => {
      const root = await Deno.makeTempDir();
      try {
        await Deno.mkdir(join(root, BAKERY.aliases));
        await Deno.writeTextFile(
          join(root, BAKERY.aliases, "space.test.ts.jsonl"),
          JSON.stringify({ date: "2026-08-21", from: OLD, to: NEW }) + "\n",
        );
        const { code, created, asked } = await fromTree(root);
        expect(code).toBe(0);
        expect(asked).toEqual([root]);
        expect(
          (await publishedManifest(created)).entries.map(({ test }) => test),
        ).toEqual([NEW]);
      } finally {
        await Deno.remove(root, { recursive: true });
      }
    });

    it("throws, and creates nothing, where the tree has no alias directory", async () => {
      const root = await Deno.makeTempDir();
      try {
        const { store, created } = fakeStore(seed());
        await saying(() =>
          expect(main(["--bootstrap", "--days", "1"], {
            store,
            root,
            now: new Date("2026-08-20T12:00:00.000Z"),
            repository: BAKERY,
            checkout: () => Promise.resolve("c".repeat(40)),
            previousManifest: noPrevious,
          })).rejects.toThrow("is not an alias directory")
        );
        expect(created.size).toBe(0);
      } finally {
        await Deno.remove(root, { recursive: true });
      }
    });
  });
});

describe("publish() over a test that disagrees with itself", () => {
  it("withholds it, and says how many it withholds and why", async () => {
    // The same commit failed and then passed, which is a flake.
    const { store, created } = fakeStore({
      [CI(DAY, "1")]: object("c1", "fail", "2026-08-20T01:00:00.000Z"),
      [CI(DAY, "2")]: object("c1", "pass", "2026-08-20T02:00:00.000Z"),
    });
    const said = await saying(() =>
      publish(["--bootstrap", "--days", "1"], {
        store,
        now: new Date("2026-08-20T12:00:00.000Z"),
        repository: {
          ...BAKERY,
          topology: suites,
        },
        previousManifest: noPrevious,
      })
    );
    expect(said).toContain("test selection: 1 withheld as flaky");
    expect((await publishedManifest(created)).withheld.map((e) => e.reason))
      .toEqual(["flaky"]);
  });
});

describe("publish() reporting what measured sets cost", () => {
  const NOW = new Date("2026-08-20T12:00:00.000Z");

  /** The one suite, measuring its one member through its one unit. */
  const measuring = () =>
    Promise.resolve<Suite[]>([{
      ...TOPOLOGY[0]!,
      measured: [{
        member: "runtime/memory",
        reachedBy: ["runtime/memory/"],
        units: [UNIT],
      }],
    }]);

  it("names a measured set costing more than `LOCAL_COVERAGE_MAX_SECONDS` with coverage on", async () => {
    // Its one unit's tests take a fraction of a second, and a batch with
    // coverage on spent 52 seconds opening it.
    const objects = seed();
    objects[CI(DAY, "3")] = laneObject("c3", "2026-08-20T03:00:00.000Z", {
      measured: true,
    });
    const { store } = fakeStore(objects);
    const said = await saying(() =>
      publish(["--bootstrap", "--days", "1"], {
        store,
        now: NOW,
        repository: {
          ...BAKERY,
          topology: measuring,
        },
        previousManifest: noPrevious,
      })
    );
    expect(said).toContain(
      "test selection: workspace-unit/runtime/memory costs 52s with " +
        "coverage on, past LOCAL_COVERAGE_MAX_SECONDS",
    );
  });

  it("says what a set costs cannot be said before a lane has run its suite with coverage on", async () => {
    const objects = seed();
    objects[CI(DAY, "3")] = laneObject("c3", "2026-08-20T03:00:00.000Z");
    const { store } = fakeStore(objects);
    const said = await saying(() =>
      publish(["--bootstrap", "--days", "1"], {
        store,
        now: NOW,
        repository: {
          ...BAKERY,
          topology: measuring,
        },
        previousManifest: noPrevious,
      })
    );
    expect(said).toContain(
      "test selection: What 1 measured set(s) or exclusion-list entries " +
        "cost with coverage on cannot be said yet: no lane has run " +
        "workspace-unit with coverage on",
    );
    expect(said).not.toContain("past LOCAL_COVERAGE_MAX_SECONDS");
  });
});

describe("publish() reporting what no lane can hold", () => {
  const NOW = new Date("2026-08-20T12:00:00.000Z");

  it("names it with the cost the bound was judged against", async () => {
    const slow = (commit: string, at: string) => {
      const body = object(commit, "pass", at);
      // One execution taking longer than a lane's whole hard bound, and
      // falling on the bound of a duration bucket so that the cost it
      // reads is exactly its own.
      return body.replace('"durationMs":40', '"durationMs":524288');
    };
    const { store } = fakeStore({
      [CI(DAY, "1")]: slow("c1", "2026-08-20T01:00:00.000Z"),
      [CI(DAY, "2")]: slow("c2", "2026-08-20T02:00:00.000Z"),
    });
    const said: string[] = [];
    const log = console.log;
    console.log = (...parts: unknown[]) => said.push(parts.join(" "));
    try {
      expect(
        await publish(["--bootstrap", "--days", "1"], {
          store,
          now: NOW,
          repository: {
            ...BAKERY,
            topology: suites,
          },
          previousManifest: noPrevious,
        }),
      )
        .toBe(0);
    } finally {
      console.log = log;
    }
    const line = said.find((said) => said.includes("unschedulable"));
    expect(line).toBeDefined();
    expect(line).toContain("space > writes");
    expect(line).toContain("8m44s");
  });

  it("names the costliest few and counts the rest", async () => {
    // A cost model charging a whole suite more than a lane can hold puts
    // every test in that suite on this list, which has run to tens of
    // thousands. One line each is more than a job summary holds, and
    // GitHub drops a summary past its bound whole.
    const objects: Record<string, string> = {};
    for (let test = 0; test < 25; test++) {
      for (const attempt of ["a", "b"]) {
        const commit = `c${test}-${attempt}`;
        const body = object(
          commit,
          "pass",
          "2026-08-20T01:00:00.000Z",
          "main",
          undefined,
          `space > writes ${test}`,
        );
        // The last of them is the slowest, so the order the lines come
        // in is visible in what they say. They are spaced wider than a
        // duration bucket, so that no two of them read as one cost.
        objects[CI(DAY, commit)] = body.replace(
          '"durationMs":40',
          `"durationMs":${400000 + test * 25000}`,
        );
      }
    }
    const { store, created } = fakeStore(objects);
    const said = await saying(() =>
      publish(["--bootstrap", "--days", "1"], {
        store,
        now: NOW,
        repository: {
          ...BAKERY,
          topology: suites,
        },
        previousManifest: noPrevious,
      })
    );
    const named = said.split("\n").filter((line) =>
      line.includes("test selection: unschedulable,")
    );
    const further = 25 - TEST_DIALS.NAMED_UNSCHEDULABLE;
    expect(named.length).toBe(TEST_DIALS.NAMED_UNSCHEDULABLE);
    expect(named[0]).toContain("space > writes 24");
    expect(said).toContain(
      `test selection: ${further} further identities cost more than a ` +
        "lane can hold",
    );
    // What the cap holds back from the log it does not hold back from
    // the manifest, which is where a consumer reads the whole of it.
    const manifest = await publishedManifest(created);
    expect(manifest.unschedulable).toHaveLength(25);
    expect(
      manifest.unschedulable.map((entry) => entry.test.n).sort(),
    ).toEqual(
      Array.from({ length: 25 }, (_, at) => `space > writes ${at}`).sort(),
    );
  });
});

describe("the baselines a publish carries", () => {
  const now = new Date("2026-09-10T00:00:00.000Z");

  /** A fetch answering a listing with nothing under the prefix. */
  const empty: typeof globalThis.fetch = () =>
    Promise.resolve(Response.json({}));

  it("carries nothing where there is no manifest to read", async () => {
    // The coverage figures a run folds are then the only source, which is
    // what rebuilds the window over the publishes that follow.
    expect(await livePrevious(now, STORE, empty)).toBeUndefined();
  });

  it("throws where the store could not be asked for the previous manifest", async () => {
    const refusing: typeof globalThis.fetch = () =>
      Promise.resolve(new Response("unavailable", { status: 503 }));
    await expect(livePrevious(now, STORE, refusing)).rejects.toThrow(
      "reading the previous manifest failed",
    );
  });

  it("publishes nothing without the baselines the previous manifest carries", async () => {
    // Their objects are ones no later run folds again, so a manifest
    // published without them would lose them for good.
    const { store, created } = fakeStore(seed());
    expect(
      await publish(["--bootstrap", "--days", "1"], {
        store,
        now: new Date("2026-08-20T12:00:00.000Z"),
        repository: {
          ...BAKERY,
          topology: suites,
        },
        previousManifest: () => Promise.reject(new Error("the store is down")),
      }),
    ).toBe(1);
    expect(created.size).toBe(0);
  });

  it("adds the measured sets of the pushes to main it folds", async () => {
    const coverage = (commit: string, branch: string, at: string) =>
      object(commit, "pass", at, branch) +
      coverageRecords({
        groups: new Map([["workspace", 900]]),
        sets: new Map([["workspace-unit/runtime/memory", 40]]),
        cold: false,
      }).map(serializeRecordLine).join("");
    const { store, created } = fakeStore({
      [CI(DAY, "1")]: coverage("c1", "main", "2026-08-20T01:00:00.000Z"),
      [CI(DAY, "2")]: coverage("c2", "fix-writes", "2026-08-20T02:00:00.000Z"),
    });
    const carried = {
      suite: "workspace-unit",
      member: "runtime/memory",
      commit: "c0",
      createdAt: "2026-08-19T23:00:00.000Z",
      uncoveredLines: 41,
    };
    expect(
      await publish(["--bootstrap", "--days", "1"], {
        store,
        now: new Date("2026-08-20T12:00:00.000Z"),
        repository: {
          ...BAKERY,
          topology: suites,
        },
        previousManifest: () =>
          Promise.resolve(sampleManifest({ coverageBaselines: [carried] })),
      }),
    ).toBe(0);
    expect((await publishedManifest(created)).coverageBaselines).toEqual([
      {
        suite: "workspace-unit",
        member: "runtime/memory",
        commit: "c1",
        createdAt: "2026-08-20T01:00:00.000Z",
        uncoveredLines: 40,
      },
      carried,
    ]);
  });
});

describe("publish() over a day read from its raw objects", () => {
  const NOW = new Date("2026-08-20T23:00:00.000Z");

  /**
   * The failures of the test the aggregate holds once a day of raw
   * objects is folded: main's first record of the test at 14:00, a
   * chunk's worth of main's runs of another test, and a workstation's
   * failure of the test at `at`. The workstation's object sorts after
   * every other by name, whenever it ran, so it is read in a later chunk.
   */
  async function failuresWith(at: string) {
    const others = Object.fromEntries(
      Array.from({ length: CHUNK }, (_, index) => [
        CI(DAY, `2${index}`),
        object(
          `o${index}`,
          "pass",
          "2026-08-20T13:00:00.000Z",
          "main",
          undefined,
          "another",
        ),
      ]),
    );
    const { store, created } = fakeStore({
      [CI(DAY, "1")]: object("c1", "pass", "2026-08-20T14:00:00.000Z"),
      ...others,
      [LOCAL(DAY, "ianh")]: localObject("c9", at),
    });
    expect(
      await publish(["--bootstrap", "--days", "1"], {
        store,
        now: NOW,
        repository: {
          ...BAKERY,
          topology: suites,
        },
        previousManifest: noPrevious,
      }),
    ).toBe(0);
    const written = [...created.keys()].find((name) =>
      name.startsWith(statePrefix(STORE))
    )!;
    return parseAggregate(
      await gunzipToText(created.get(written)!),
      TEST_DIALS,
    )!
      .states[JSON.stringify(["unit", "memory", "space > writes"])]!
      .failuresByDay;
  }

  it("counts a workstation's failure from after main recorded the test", async () => {
    expect(await failuresWith("2026-08-20T15:00:00.000Z"))
      .toEqual({ "2026-08-20": 1 });
  });

  it("counts none from before it, though its object is read after", async () => {
    expect(await failuresWith("2026-08-20T09:00:00.000Z")).toEqual({});
  });
});
