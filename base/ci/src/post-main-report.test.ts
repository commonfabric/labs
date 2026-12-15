import { expect } from "@std/expect";
import { join, relative } from "@std/path";

import {
  coverageRecords,
  RECORD_SCHEMA_VERSION,
  type RunContext,
  sampleEntry,
  sampleManifest,
  testIdentityKey,
} from "@commonfabric/test-support/records";

import type { WorkflowRun } from "./ci-check-lib.ts";
import { MAIN_REPORT_MARKER } from "./test-selection/report.ts";
import type { Suite } from "./test-topology/suite.ts";
import { coverageGateSuite } from "./test-topology/coverage-gates.ts";
import type { TestRecord } from "@commonfabric/test-support/records";
import { describe, it } from "@commonfabric/test-support/test";

import type { ManifestFetch } from "./test-selection/store.ts";
import { excusedMeasurementName } from "./lane-measurement.ts";
import { ciSubmissionsPrefix, type RecordStore } from "./record-store.ts";
import type { CoverageMember, Repository } from "./repository.ts";
import { buildZipForTestingOnly } from "./for-testing-only.ts";
import {
  GitHubRepository,
  isReportable,
  main,
  manifestView,
  outcomesFromStore,
  type PullRequestFacts,
  pullRequestOf,
  recordsInDirectory,
  runPartitions,
  type StoredRun,
} from "./post-main-report.ts";
import { type FullRun, platform } from "./ci-capabilities.ts";
import {
  TEST_DIALS,
  TEST_PLATFORM,
  testRepository,
} from "./test-selection/testing.ts";

//
// Fixtures
//

/** The one member these cases measure, which holds every test they name. */
const BAKERY_MEMBERS: CoverageMember[] = [{
  name: "runtime/bakery",
  scope: "bakery",
  sources: ["runtime/bakery"],
}];

/** The root the reporter is told its checkout is at, where none exists. */
const ROOT = "/bakery";

/**
 * Two alias directories outside every tree, removed when this file's tests
 * end: one holding no alias line, and one renaming `kneads` to `kneads the
 * dough` from the first of September, after `manifest` below was published.
 */
const NO_ALIASES = await Deno.makeTempDir({ prefix: "bakery-aliases-" });
const RENAMED = await Deno.makeTempDir({ prefix: "bakery-aliases-" });
await Deno.writeTextFile(
  join(RENAMED, "bakery.test.ts.jsonl"),
  JSON.stringify({
    date: "2026-09-01",
    from: { k: "unit", s: "bakery", n: "kneads" },
    to: { k: "unit", s: "bakery", n: "kneads the dough" },
  }) + "\n",
);
globalThis.addEventListener("unload", () => {
  Deno.removeSync(NO_ALIASES, { recursive: true });
  Deno.removeSync(RENAMED, { recursive: true });
});

/**
 * The repository these cases report on. Its figures count the TypeScript
 * under its one member, its tree declares no suite unless a case says
 * otherwise, and its checkout holds no alias line.
 */
const BAKERY: Repository = testRepository({
  aliases: relative(ROOT, NO_ALIASES),
  coverage: {
    members: () => Promise.resolve(BAKERY_MEMBERS),
    excluded: new Map(),
    sources: {
      ...testRepository().coverage.sources,
      roots: ["runtime/bakery"],
      tracks: (path) => path.startsWith("runtime/bakery/"),
      group: (path) =>
        path.startsWith("runtime/bakery/") && path.endsWith(".ts")
          ? "runtime/bakery"
          : undefined,
    },
  },
});

/** What `BAKERY`'s pull requests are planned under. */
const PLANNING = {
  dials: TEST_DIALS,
  excluded: BAKERY.coverage.excluded,
  capabilities: BAKERY.capabilities,
};

/**
 * The bakery as GitHub answers about it, in an environment naming no other
 * repository as the run's host.
 */
const github = new GitHubRepository(BAKERY, () => undefined);

/** A git for a case that reaches none. */
const NO_GIT = () => Promise.reject(new Error("this case runs no git"));

/** One request the poster made, as the fetch stub recorded it. */
interface Recorded {
  method: string;
  url: string;
  body?: string;
}

/** One comment a pull request is already carrying. */
interface Existing {
  body: string;

  /** The login it was written under. */
  author: string;
}

/**
 * Runs one of the posters against a pull request already carrying these
 * comments, and reports what it asked GitHub to do.
 */
async function posting(
  post: "postReport" | "withdrawReport",
  body: string,
  existing: readonly Existing[],
): Promise<Recorded[]> {
  const requests: Recorded[] = [];
  const original = globalThis.fetch;
  globalThis.fetch = ((input: string | URL | Request, init?: RequestInit) => {
    const url = typeof input === "string" ? input : input.toString();
    const method = init?.method ?? "GET";
    if (method === "POST" || method === "PATCH") {
      requests.push({
        method,
        url,
        body: JSON.parse(String(init?.body)).body,
      });
      return Promise.resolve(
        new Response(JSON.stringify({ id: 1 }), {
          status: method === "POST" ? 201 : 200,
        }),
      );
    }
    requests.push({ method, url });
    return Promise.resolve(
      new Response(
        JSON.stringify(
          existing.map((comment, index) => ({
            id: index + 1,
            body: comment.body,
            user: { login: comment.author },
          })),
        ),
        { status: 200 },
      ),
    );
  }) as typeof fetch;
  try {
    await github[post](4211, body);
  } finally {
    globalThis.fetch = original;
  }
  return requests.filter((request) => request.method !== "GET");
}

/** A run as the workflow-runs interface describes one. */
function workflowRun(fields: Partial<WorkflowRun>): WorkflowRun {
  return {
    id: 1,
    html_url: "https://ci/run/1",
    head_sha: "a".repeat(40),
    head_branch: "main",
    created_at: "2026-09-07T06:00:00Z",
    run_started_at: "2026-09-07T06:00:00Z",
    conclusion: "success",
    event: "push",
    ...fields,
  } as WorkflowRun;
}

/** One `test-records-*` artifact holding these records, as a zip. */
async function recordsZip(
  records: readonly TestRecord[],
): Promise<Uint8Array> {
  return await buildZipForTestingOnly(
    "records.ndjson",
    new TextEncoder().encode(
      records.map((record) => JSON.stringify(record)).join("\n") + "\n",
    ),
    0,
  );
}

/** One run's coverage artifact, carrying the figures a case names. */
async function coverageZip(
  uncovered: Readonly<Record<string, number>>,
  sets: Readonly<Record<string, number>> = {},
): Promise<Uint8Array> {
  return await recordsZip(coverageRecords({
    groups: new Map(Object.entries(uncovered)),
    sets: new Map(Object.entries(sets)),
    cold: false,
  }));
}

/** One test's record, which is all any of these cases needs of one. */
function record(name: string, outcome: TestRecord["outcome"]): TestRecord {
  return {
    line: "record",
    test: { k: "unit", s: "bakery", n: name },
    outcome,
    durationMs: 1,
  };
}

/**
 * The context line a pull request's run writes ahead of its records,
 * naming the merge it tested. The branch tip is `b` repeated.
 */
function tested(commit: string): RunContext {
  return {
    schema: RECORD_SCHEMA_VERSION,
    line: "context",
    reportId: "01J8Z3K4Q5R6S7T8V9W0X1Y2Z3",
    repo: "commonfabric/bakery",
    commit,
    dirty: false,
    env: "ci",
    ci: {
      workflowRunId: "3",
      runAttempt: 1,
      workflow: "CI",
      job: "Test",
      headCommit: "b".repeat(40),
      event: "pull_request",
    },
    os: "linux",
    arch: "x86_64",
    denoVersion: "2.5.0",
    startedAt: "2026-09-07T05:40:00Z",
  };
}

/**
 * The name of an object the store holds for a run in the continuous
 * integration provider, under the day `day` its attempt started.
 */
function stored(day: string, stem: string): string {
  return `${
    ciSubmissionsPrefix(BAKERY.store)
  }/v${RECORD_SCHEMA_VERSION}/${day}/` +
    `${stem}.ndjson`;
}

/** A record a lane wrote about itself, which says the run ran in lanes. */
const laneMeasurement: TestRecord = {
  line: "record",
  test: { k: "gate", s: "ci", n: "ci-lane batch workspace-unit" },
  outcome: "pass",
  durationMs: 1,
};

/** The record a lane writes for a test whose failures it excused. */
function excusing(name: string): TestRecord {
  return {
    line: "record",
    test: {
      k: "gate",
      s: "ci",
      n: excusedMeasurementName(
        testIdentityKey({ k: "unit", s: "bakery", n: name }),
      ),
    },
    outcome: "pass",
    durationMs: 0,
  };
}

const kneads = { k: "unit", s: "bakery", n: "kneads" };
const proves = { k: "unit", s: "bakery", n: "proves" };

/** The one unit every test these cases name lives in. */
const bakeryUnit = "runtime/bakery/test/bakery.test.ts";

/** A tree holding one suite of one unit, which is where these tests live. */
const suites: Suite[] = [{
  id: "workspace-unit",
  recordSurfaces: [{ kind: "unit", scope: "bakery" }],
  needs: ["deno", TEST_PLATFORM.id],
  units: [bakeryUnit],
  unavailable: [],
  whole: [],
  locate: () => undefined,
  command: () => Promise.resolve([]),
}];

/** A manifest holding `kneads` back as too flaky to judge a change by. */
const manifest = sampleManifest({
  entries: [
    sampleEntry(kneads, {
      unit: bakeryUnit,
      flakeRate: 0.5,
      flakeEvidence: { flakes: 20, runs: 20 },
      cost: 1,
    }),
    // No counts, as an entry from a manifest written before they were
    // published has none.
    sampleEntry(proves, {
      unit: bakeryUnit,
      flakeRate: 0.002,
      cost: 1,
      inputs: { catches: 3, sources: 2, churn: 0 },
    }),
  ],
  withheld: [{ test: kneads, suite: "workspace-unit", reason: "flaky" }],
});

/** What one case says the world outside the reporter holds. */
interface World {
  /** The run named in the event, and the run at the commit's parent. */
  runs: readonly WorkflowRun[];

  /** What each run's `test-records-*` artifact holds, by run id. */
  records: Record<number, readonly TestRecord[]>;

  /** The commit subject `git log` gives. */
  subject: string;

  /** The comments the pull request is already carrying. */
  comments: readonly Existing[];

  /** Whether the pull request exists. */
  pullRequest?: boolean;

  /** Uncovered lines per source group, by run id, where a case gives them. */
  uncovered?: Record<number, Record<string, number>>;

  /**
   * Uncovered lines per measured set, by run id, carried in the coverage
   * artifact of a run `uncovered` gives figures for.
   */
  setsUncovered?: Record<number, Record<string, number>>;

  /** The labels the pull request carries. */
  labels?: readonly string[];

  /** The run whose records artifact refuses to download. */
  unreadable?: number;

  /**
   * When each commit was made, by its hash, as the commits interface
   * gives it; null for a commit that interface cannot find. A commit the
   * case does not name was made at five in the morning.
   */
  committed?: Record<string, string | null>;

  /** What the store gives for a manifest, by the moment it is asked at. */
  manifests?: Record<string, ManifestFetch>;

  /** The suites the tree declares. */
  suites?: Suite[];

  /** Every moment a manifest was asked for at, which the case fills in. */
  resolved?: string[];

  /**
   * Whether the pull request has a run of its own, run 3 at its head.
   * Where a case does not say, it has one exactly when the case gives
   * that run's records.
   */
  theirRun?: boolean;

  /**
   * What the pull request's own run recorded, as the store holds it, where
   * the case gives that run's records.
   */
  theirRecords?: readonly (TestRecord | RunContext)[];

  /** The checkout's alias directory; `NO_ALIASES` where a case gives none. */
  aliases?: string;
}

/**
 * Runs the whole reporter against one world, in an environment carrying a
 * token, an event naming the world's first run, and `env`, and reports what
 * it asked GitHub to write. Everything it reads over the network goes
 * through the one stub; the checkout, the tree and the store come through
 * its deps. Throws the annotation of a reporter that stopped.
 */
async function reporting(
  world: World,
  dryRun = false,
  env: Readonly<Record<string, string>> = {},
): Promise<Recorded[]> {
  const requests: Recorded[] = [];
  const original = globalThis.fetch;
  const log = console.log;
  const annotations: string[] = [];
  const event = await Deno.makeTempDir({ prefix: "run-report-" });
  await Deno.writeTextFile(
    `${event}/event.json`,
    JSON.stringify({ workflow_run: world.runs[0] }),
  );
  const environment: Record<string, string> = {
    GITHUB_TOKEN: "token",
    GITHUB_EVENT_PATH: `${event}/event.json`,
    ...env,
  };
  console.log = (...data: unknown[]) => {
    if (String(data[0]).startsWith("::warning")) {
      annotations.push(String(data[0]));
    } else log(...data);
  };

  globalThis.fetch = (async (
    input: string | URL | Request,
    init?: RequestInit,
  ) => {
    const url = typeof input === "string" ? input : input.toString();
    const method = init?.method ?? "GET";
    if (method === "POST" || method === "PATCH") {
      requests.push({
        method,
        url,
        body: JSON.parse(String(init?.body)).body,
      });
      return new Response(JSON.stringify({ id: 1 }), { status: 201 });
    }
    if (/\/actions\/runs\/\d+$/.test(url)) {
      const id = Number(url.match(/runs\/(\d+)$/)![1]);
      const run = world.runs.find((candidate) => candidate.id === id);
      if (run === undefined) {
        return new Response("no", { status: 404, statusText: "Not Found" });
      }
      return Response.json(run);
    }
    if (url.includes("/actions/workflows/")) {
      const sha = new URL(url).searchParams.get("head_sha");
      const theirRun = world.theirRun ?? world.theirRecords !== undefined;
      const theirs = !theirRun ? [] : [workflowRun({
        id: 3,
        head_sha: "b".repeat(40),
        event: "pull_request",
      })];
      return Response.json({
        workflow_runs: [...world.runs, ...theirs].filter((run) =>
          run.head_sha === sha
        ),
      });
    }
    if (url.endsWith("/zip")) {
      const id = Number(url.match(/artifacts\/(\d+)\/zip/)![1]);
      // An artifact id over a hundred is a run's coverage; under it, the
      // records of the run with that id.
      if (id > 100) {
        const lines = world.uncovered?.[id - 100];
        if (lines === undefined) {
          return new Response("no", { status: 404, statusText: "Not Found" });
        }
        const sets = world.setsUncovered?.[id - 100];
        return new Response(await coverageZip(lines, sets) as BodyInit, {
          status: 200,
        });
      }
      if (world.unreadable === id) {
        return new Response("no", { status: 404, statusText: "Not Found" });
      }
      const body = await recordsZip(world.records[id] ?? []);
      return new Response(body as BodyInit, { status: 200 });
    }
    if (url.includes("/artifacts")) {
      const id = Number(url.match(/runs\/(\d+)\/artifacts/)![1]);
      // A run the case gives no figures for uploaded no coverage.
      const artifacts = [
        { id, name: "test-records-Test", size_in_bytes: 1, expired: false },
        ...world.uncovered?.[id] === undefined ? [] : [{
          id: id + 100,
          name: "test-records-coverage-a1",
          size_in_bytes: 1,
          expired: false,
        }],
      ];
      return Response.json({ total_count: artifacts.length, artifacts });
    }
    if (/\/pulls\/\d+$/.test(url)) {
      if (world.pullRequest === false) {
        return new Response("no", { status: 404, statusText: "Not Found" });
      }
      return Response.json({
        head: { sha: "b".repeat(40) },
        labels: (world.labels ?? []).map((name) => ({ name })),
      });
    }
    if (url.includes("/commits/")) {
      const date = world.committed?.[url.slice(url.lastIndexOf("/") + 1)];
      if (date === null) {
        return new Response("no", { status: 404, statusText: "Not Found" });
      }
      return Response.json({
        commit: { committer: { date: date ?? "2026-09-07T05:00:00Z" } },
      });
    }
    if (url.includes("/issues/") && url.includes("/comments")) {
      return Response.json(
        world.comments.map((comment, index) => ({
          id: index + 1,
          body: comment.body,
          user: { login: comment.author },
        })),
      );
    }
    // The store, which holds the pull request's own run under the day it
    // started where a case gives its records, and otherwise nothing, so
    // that run reads as one nothing is known about.
    if (url.includes("/storage/v1/")) {
      const prefix = new URL(url).searchParams.get("prefix") ?? "";
      const names = world.theirRecords === undefined
        ? []
        : [stored("2026/09/07", "run-3-Test")];
      return Response.json({
        items: names.filter((name) => name.startsWith(prefix))
          .map((name) => ({ name })),
      });
    }
    return new Response(
      (world.theirRecords ?? []).map((line) => JSON.stringify(line))
        .join("\n") + "\n",
      { status: 200 },
    );
  }) as typeof fetch;

  let code: number;
  try {
    code = await main(dryRun ? ["--dry-run"] : [], {
      repository: {
        ...BAKERY,
        topology: () => Promise.resolve(world.suites ?? []),
        aliases: relative(ROOT, world.aliases ?? NO_ALIASES),
      },
      root: ROOT,
      env: (name) => environment[name],
      git: (...args: string[]) => {
        if (args[0] === "log") return Promise.resolve(`${world.subject}\n`);
        if (args[0] === "rev-parse") {
          return Promise.resolve(`${"c".repeat(40)}\n`);
        }
        if (args[0] === "cat-file") return Promise.resolve("");
        if (args.includes("--diff-filter=A")) return Promise.resolve("");
        return Promise.resolve("runtime/bakery/src/oven.ts\n");
      },
      manifest: ({ at }) => {
        world.resolved?.push(at);
        return Promise.resolve(
          world.manifests?.[at] ?? { absent: "nothing published yet" },
        );
      },
    });
  } finally {
    globalThis.fetch = original;
    console.log = log;
    await Deno.remove(event, { recursive: true });
  }
  if (annotations.length > 0) throw new Error(annotations.join("\n"));
  expect(code).toBe(0);
  return requests.filter((request) => request.method !== "GET");
}

describe("post-main-report", () => {
  describe("pullRequestOf()", () => {
    it("reads the number a squash merge puts in the subject", () => {
      expect(pullRequestOf("fix(oven): hold the temperature (#7008)"))
        .toBe(7008);
    });

    it("takes the merge's own number when the subject names two", () => {
      expect(pullRequestOf("revert of (#6900), reland (#7008)")).toBe(7008);
    });

    // A commit pushed straight to the default branch has none, and that is
    // why nothing is posted rather than a pull request being guessed at.
    it("finds none in a subject that names none", () => {
      expect(pullRequestOf("fix(oven): hold the temperature")).toBeUndefined();
    });

    it("does not read an issue reference as a pull request", () => {
      expect(pullRequestOf("close #7008 by holding the temperature"))
        .toBeUndefined();
    });
  });

  describe("isReportable()", () => {
    const run = (fields: Partial<WorkflowRun>): WorkflowRun =>
      ({
        event: "push",
        head_branch: "main",
        conclusion: "success",
        ...fields,
      }) as WorkflowRun;

    it("takes a finished push to the default branch", () => {
      expect(isReportable(run({}), "main")).toBe(true);
      expect(isReportable(run({ conclusion: "failure" }), "main")).toBe(true);
    });

    // A workflow_run payload describes the run it names, so these are the
    // triggering run's own facts and mean what they say.
    it("leaves a pull request's run and another branch alone", () => {
      expect(isReportable(run({ event: "pull_request" }), "main")).toBe(false);
      expect(isReportable(run({ head_branch: "a-branch" }), "main")).toBe(
        false,
      );
    });

    it("takes the default branch the repository names, and no other", () => {
      expect(isReportable(run({ head_branch: "trunk" }), "trunk")).toBe(true);
      expect(isReportable(run({}), "trunk")).toBe(false);
    });

    // A run killed at its bound is the shape a hanging test takes, and
    // every note needs evidence rather than the absence of it, so what
    // such a run did record is worth reading.
    it("takes a run killed at its bound", () => {
      expect(isReportable(run({ conclusion: "cancelled" }), "main")).toBe(true);
      expect(isReportable(run({ conclusion: "timed_out" }), "main")).toBe(true);
    });

    it("leaves a run that never started alone", () => {
      expect(isReportable(run({ conclusion: "skipped" }), "main")).toBe(false);
      expect(isReportable(run({ conclusion: "action_required" }), "main")).toBe(
        false,
      );
    });
  });

  describe("runAt()", () => {
    /** Answers one workflow-runs listing with these runs. */
    async function asking(
      runs: readonly Partial<WorkflowRun>[],
    ): Promise<{ url: string; found?: number }> {
      const original = globalThis.fetch;
      let url = "";
      globalThis.fetch = ((input: string | URL | Request) => {
        url = typeof input === "string" ? input : input.toString();
        return Promise.resolve(
          new Response(JSON.stringify({ workflow_runs: runs }), {
            status: 200,
          }),
        );
      }) as typeof fetch;
      try {
        const run = await github.runAt("a".repeat(40), "push");
        return run === undefined ? { url } : { url, found: run.id };
      } finally {
        globalThis.fetch = original;
      }
    }

    it("asks for the finished runs at that commit on the branch", async () => {
      const { url } = await asking([]);
      expect(url).toContain(
        "/repos/commonfabric/bakery/actions/workflows/bakery.yml/runs?",
      );
      expect(url).toContain(`head_sha=${"a".repeat(40)}`);
      expect(url).toContain("status=completed");
      expect(url).toContain("branch=main");
      expect(url).toContain("event=push");
    });

    it("takes the newest run at that commit that left records", async () => {
      const { found } = await asking([
        { id: 3, conclusion: "skipped" },
        { id: 2, conclusion: "cancelled" },
        { id: 1, conclusion: "success" },
      ]);
      expect(found).toBe(2);
    });

    it("finds nothing when no run at that commit left any", async () => {
      const { found } = await asking([{ id: 3, conclusion: "skipped" }]);
      expect(found).toBeUndefined();
    });
  });

  describe("runPartitions()", () => {
    it("gives one day for a run that was never re-run", () => {
      expect(runPartitions({
        created_at: "2026-09-07T06:53:17Z",
        run_started_at: "2026-09-07T06:53:17Z",
      } as WorkflowRun)).toEqual(["2026/09/07"]);
    });

    // An object is named for the day its attempt started, so a run
    // re-run after a UTC midnight has its two attempts under two days.
    it("gives both days for a run re-run after a midnight", () => {
      expect(runPartitions({
        created_at: "2026-09-06T23:57:12Z",
        run_started_at: "2026-09-07T00:14:02Z",
      } as WorkflowRun)).toEqual(["2026/09/06", "2026/09/07"]);
    });

    it("gives every day a run spent between its first and last attempt", () => {
      expect(runPartitions({
        created_at: "2026-09-05T23:57:12Z",
        run_started_at: "2026-09-07T00:14:02Z",
      } as WorkflowRun)).toEqual(["2026/09/05", "2026/09/06", "2026/09/07"]);
    });

    it("gives no day for a run timed with nothing that is a moment", () => {
      expect(runPartitions({
        created_at: "not a moment",
        run_started_at: "not a moment",
      } as WorkflowRun)).toEqual([]);
    });

    it("gives the day it can read when the other is not a moment", () => {
      expect(runPartitions({
        created_at: "2026-09-07T06:53:17Z",
        run_started_at: "not a moment",
      } as WorkflowRun)).toEqual(["2026/09/07"]);
    });
  });

  describe("manifestView()", () => {
    /** What a pull request carrying no label asks of its run. */
    const DEFAULT_RUN = { full: false, scale: 1, ...PLANNING };

    it("rebuilds the plan the pull request's labels asked for", () => {
      // Nothing chosen by score: the run held only what had to run.
      const mandatoryOnly = manifestView(
        manifest,
        suites,
        new Set(),
        new Set(),
        [],
        { ...DEFAULT_RUN, scale: 0 },
      );
      expect(mandatoryOnly.selected.has(testIdentityKey(proves))).toBe(false);
      expect(mandatoryOnly.crowded).toBe(true);
      // Everything, the flaky test the default plan holds back included.
      const full = manifestView(manifest, suites, new Set(), new Set(), [], {
        ...DEFAULT_RUN,
        full: true,
      });
      expect(full.selected.has(testIdentityKey(kneads))).toBe(true);
      expect(full.withheld.size).toBe(0);
      const unlabelled = manifestView(
        manifest,
        suites,
        new Set(),
        new Set(),
        [],
        DEFAULT_RUN,
      );
      expect(unlabelled.selected.has(testIdentityKey(kneads))).toBe(false);
    });

    it("plans a platform run whole only nightly whole where the labels ask for every test", () => {
      const kiln = platform("kiln", "the kiln's runners", "nightly");
      const view = (full: boolean) =>
        manifestView(
          manifest,
          suites.map((suite) => ({ ...suite, needs: ["deno", kiln.id] })),
          new Set(),
          new Set(),
          [],
          { ...DEFAULT_RUN, full, capabilities: new Map([[kiln.id, kiln]]) },
        );
      expect(view(true).selected.has(testIdentityKey(kneads))).toBe(true);
      expect(view(true).withheld.size).toBe(0);
      expect(view(false).selected.has(testIdentityKey(kneads))).toBe(false);
    });

    it("plans no test chosen by score on a platform run whole only nightly", () => {
      const chosen = (fullRun: FullRun) => {
        const kiln = platform("kiln", "the kiln's runners", fullRun);
        return manifestView(
          manifest,
          suites.map((suite) => ({ ...suite, needs: ["deno", kiln.id] })),
          new Set(),
          new Set(),
          [],
          { ...DEFAULT_RUN, capabilities: new Map([[kiln.id, kiln]]) },
        ).selected.has(testIdentityKey(proves));
      };
      expect(chosen("nightly")).toBe(false);
      expect(chosen("every-push")).toBe(true);
    });

    it("reports what the packing reached and what was held back", () => {
      const view = manifestView(
        manifest,
        suites,
        new Set(),
        new Set(),
        [],
        DEFAULT_RUN,
      );
      expect(view.manifest).toBe(true);
      expect(view.withheld.get(testIdentityKey(kneads))).toBe("flaky");
      expect(view.selected.has(testIdentityKey(proves))).toBe(true);
      expect(view.unschedulable.size).toBe(0);
      expect(view.crowded).toBe(false);
    });

    // A unit the tree holds and the manifest does not know is mandatory,
    // and a suite overhead past the bound a lane runs under puts it past
    // the whole run's budget and leaves no lane able to hold `proves`.
    // `kneads` is withheld, and a unit that runs whole runs it, so the
    // packing holds `proves` back with it.
    it("carries the tests held back with their unit", () => {
      const view = manifestView(
        manifest,
        [{ ...suites[0]!, whole: [bakeryUnit] }],
        new Set(),
        new Set(),
        [],
        DEFAULT_RUN,
      );
      expect([...view.heldWithUnit]).toEqual([testIdentityKey(proves)]);
      expect(view.selected.has(testIdentityKey(proves))).toBe(false);
      expect(
        manifestView(
          manifest,
          suites,
          new Set(),
          new Set(),
          [],
          DEFAULT_RUN,
        )
          .heldWithUnit
          .size,
      )
        .toBe(0);
    });

    it("carries what the packing says about room and cost", () => {
      const oven = "runtime/bakery/test/oven.test.ts";
      const view = manifestView(
        {
          ...manifest,
          calibration: {
            setupCost: {},
            suites: {
              "workspace-unit": {
                overhead: 10_000,
                correction: 1,
                unitOverhead: 0,
              },
            },
            prologue: 0,
          },
        },
        [{ ...suites[0]!, units: [bakeryUnit, oven] }],
        new Set(),
        new Set(),
        [],
        DEFAULT_RUN,
      );
      expect(view.crowded).toBe(true);
      expect(view.unschedulable.has(testIdentityKey(proves))).toBe(true);
      expect(view.selected.has(testIdentityKey(proves))).toBe(false);
    });

    it("counts a gate the packing chose among what it reached", () => {
      // A gate is in no lane, and the packing chose it all the same.

      const measured: Suite = {
        ...suites[0]!,
        measured: [{
          member: "runtime/bakery",
          reachedBy: ["runtime/bakery/"],
          units: [bakeryUnit],
        }],
      };
      const gate = {
        k: "gate",
        s: "bakery",
        n: "coverage-gate workspace-unit/runtime/bakery",
      };
      const withGate = {
        ...manifest,
        entries: [
          ...manifest.entries,
          sampleEntry(gate, {
            suite: "coverage-gate",
            unit: "workspace-unit/runtime/bakery",
            score: 0.9,
          }),
        ],
      };
      const topology = [
        measured,
        coverageGateSuite([measured], BAKERY_MEMBERS),
      ];
      expect(
        manifestView(
          withGate,
          topology,
          new Set(["runtime/bakery/src/x.ts"]),
          new Set(),
          [],
          DEFAULT_RUN,
        )
          .selected.has(testIdentityKey(gate)),
      ).toBe(true);
      expect(
        manifestView(
          withGate,
          topology,
          new Set(["docs/README.md"]),
          new Set(),
          [],
          DEFAULT_RUN,
        )
          .selected.has(testIdentityKey(gate)),
      ).toBe(false);
    });

    it("carries the flake counts and the new real test failures behind every entry", () => {
      const view = manifestView(
        manifest,
        suites,
        new Set(),
        new Set(),
        [],
        DEFAULT_RUN,
      );
      expect(view.flakes.get(testIdentityKey(kneads)))
        .toEqual({ flakes: 20, runs: 20 });
      // An entry with no counts is still a key, since membership is what
      // says the store has seen the test at all.
      expect(view.flakes.has(testIdentityKey(proves))).toBe(true);
      expect(view.flakes.get(testIdentityKey(proves))).toBeUndefined();
      expect(view.newRealTestFailures.get(testIdentityKey(proves))).toBe(3);
    });

    // Which unit a test lives in is what says whether a run that did not
    // record it ran its unit at all.
    it("carries the unit every entry lives in", () => {
      const view = manifestView(
        manifest,
        suites,
        new Set(),
        new Set(),
        [],
        DEFAULT_RUN,
      );
      expect(view.units.get(testIdentityKey(kneads)))
        .toBe(`workspace-unit\t${bakeryUnit}`);
    });

    describe("a test the manifest does not hold", () => {
      // `rises` lives in `oven.test.ts`, which nothing has measured. The
      // tree places it by the file its record names.

      const oven = "runtime/bakery/test/oven.test.ts";
      const rises = { k: "unit", s: "bakery", n: "rises" };
      const tree: Suite[] = [{
        ...suites[0]!,
        units: [bakeryUnit, oven],
        locate: (record) =>
          record.file === undefined
            ? undefined
            : { level: "unit", unit: record.file },
      }];
      const recorded = [{ test: rises, file: oven }];

      it("is placed in its unit, and the unit is placed by the packing", () => {
        const view = manifestView(
          manifest,
          tree,
          new Set(),
          new Set(),
          recorded,
          DEFAULT_RUN,
        );
        expect(view.units.get(testIdentityKey(rises)))
          .toBe(`workspace-unit\t${oven}`);
        expect(view.placed.has(`workspace-unit\t${oven}`)).toBe(true);
      });

      it("is placed in no unit where the tree cannot locate its record", () => {
        const view = manifestView(
          manifest,
          tree,
          new Set(),
          new Set(),
          [{ test: rises }],
          DEFAULT_RUN,
        );
        expect(view.units.has(testIdentityKey(rises))).toBe(false);
      });

      it("is held back with a unit that runs whole and holds a flaky test", () => {
        // `kneads` is withheld and `bakery.test.ts` runs whole, so a new
        // test recorded in it was held back with it.

        const slices = { k: "unit", s: "bakery", n: "slices" };
        const view = manifestView(
          manifest,
          [{ ...tree[0]!, whole: [bakeryUnit] }],
          new Set(),
          new Set(),
          [{ test: slices, file: bakeryUnit }],
          DEFAULT_RUN,
        );
        expect(view.heldWithUnit.has(testIdentityKey(slices))).toBe(true);
      });

      it("shares what no lane can hold with the unit nothing has measured", () => {
        // The suite's fixed charge is past what any lane can hold, and the
        // unit landed on the default branch before the change, so it is
        // not forced in.

        const view = manifestView(
          {
            ...manifest,
            calibration: {
              setupCost: {},
              suites: {
                "workspace-unit": {
                  overhead: 10_000,
                  correction: 1,
                  unitOverhead: 0,
                },
              },
              prologue: 0,
            },
          },
          tree,
          new Set(),
          new Set([oven]),
          recorded,
          DEFAULT_RUN,
        );
        expect(view.placed.has(`workspace-unit\t${oven}`)).toBe(false);
        expect(view.unschedulable.has(testIdentityKey(rises))).toBe(true);
      });
    });

    // The tree decides what exists. A manifest naming a unit this tree no
    // longer holds is work no run could have done, so nothing about it
    // reaches the packing.
    it("drops an entry naming a unit the tree no longer holds", () => {
      const view = manifestView(
        manifest,
        [{ ...suites[0]!, units: [] }],
        new Set(),
        new Set(),
        [],
        DEFAULT_RUN,
      );
      expect(view.selected.size).toBe(0);
    });
  });

  describe("outcomesFromStore()", () => {
    /**
     * Answers each store listing with the objects among these whose names
     * are under the prefix it asks for, each one record, under a context
     * naming the commit given for it where one is. An object is named for
     * its day, as `stored()` names it.
     */
    async function fromStore(
      names: readonly string[],
      commits: Readonly<Record<string, string>> = {},
      run: WorkflowRun = workflowRun({ id: 5 }),
      store: RecordStore = BAKERY.store,
    ): Promise<StoredRun | undefined> {
      const original = globalThis.fetch;
      globalThis.fetch = ((input: string | URL | Request) => {
        const url = typeof input === "string" ? input : input.toString();
        if (url.includes("/storage/v1/")) {
          const prefix = new URL(url).searchParams.get("prefix") ?? "";
          return Promise.resolve(
            Response.json({
              items: names.filter((name) => name.startsWith(prefix))
                .map((name) => ({ name })),
            }),
          );
        }
        const commit = commits[url.slice(url.lastIndexOf("/") + 1)];
        return Promise.resolve(
          new Response(
            [
              ...(commit === undefined ? [] : [tested(commit)]),
              record("kneads", "pass"),
            ].map((line) => JSON.stringify(line)).join("\n") + "\n",
            { status: 200 },
          ),
        );
      }) as typeof fetch;
      try {
        return await outcomesFromStore(run, store);
      } finally {
        globalThis.fetch = original;
      }
    }

    it("folds the records of every object the run wrote", async () => {
      const outcomes = await fromStore([stored("2026/09/07", "run-5-Test")]);
      expect(outcomes?.outcomes.get('["unit","bakery","kneads"]'))
        .toEqual({ passed: 1, failed: 0 });
    });

    it("reads the run's objects from the store it is given", async () => {
      const names = [stored("2026/09/07", "run-5-Test")];
      expect(await fromStore(names)).not.toBeUndefined();
      expect(
        await fromStore(names, {}, workflowRun({ id: 5 }), {
          ...BAKERY.store,
          records: "elsewhere/test-records",
        }),
      ).toBeUndefined();
    });

    it("reads each object once where a re-run's attempts are under two days", async () => {
      // The run was created one day and re-run the next, so each attempt
      // wrote its object under its own day, and both days are listed.

      const outcomes = await fromStore(
        [
          stored("2026/09/07", "run-5-Test-1"),
          stored("2026/09/08", "run-5-Test-2"),
        ],
        {},
        workflowRun({
          id: 5,
          created_at: "2026-09-07T23:00:00Z",
          run_started_at: "2026-09-08T01:00:00Z",
        }),
      );
      expect(outcomes?.outcomes.get('["unit","bakery","kneads"]'))
        .toEqual({ passed: 2, failed: 0 });
    });

    it("names the commit every report of the run tested", async () => {
      const found = await fromStore(
        [
          stored("2026/09/07", "run-5-Test-1"),
          stored("2026/09/07", "run-5-Test-2"),
        ],
        {
          "run-5-Test-1.ndjson": "d".repeat(40),
          "run-5-Test-2.ndjson": "d".repeat(40),
        },
      );
      expect(found?.commit).toBe("d".repeat(40));
      expect(found?.outcomes.get('["unit","bakery","kneads"]'))
        .toEqual({ passed: 2, failed: 0 });
    });

    it("names no commit where the reports name several", async () => {
      const found = await fromStore(
        [
          stored("2026/09/07", "run-5-Test-1"),
          stored("2026/09/07", "run-5-Test-2"),
        ],
        {
          "run-5-Test-1.ndjson": "d".repeat(40),
          "run-5-Test-2.ndjson": "e".repeat(40),
        },
      );
      expect(found?.outcomes.size).toBe(1);
      expect(found?.commit).toBeUndefined();
    });

    // A run whose records never arrived is a run nothing is known about,
    // not a run that skipped every test it did not record.
    it("gives nothing for a run the store holds nothing for", async () => {
      expect(await fromStore([])).toBeUndefined();
    });
  });

  describe("recordsInDirectory()", () => {
    it("reads every record line the artifact holds", async () => {
      const directory = await Deno.makeTempDir({ prefix: "records-" });
      try {
        await Deno.writeTextFile(
          `${directory}/records.ndjson`,
          JSON.stringify(record("kneads", "fail")) + "\nnot a record\n",
        );
        const records = await recordsInDirectory(directory);
        expect(records.length).toBe(1);
        expect(records[0]!.outcome).toBe("fail");
      } finally {
        await Deno.remove(directory, { recursive: true });
      }
    });

    // An artifact without the file is one whose gathering stopped part
    // way. It reads as empty, which `recordsInDirectory()` says is safe.
    it("reads nothing from an artifact carrying no records file", async () => {
      const directory = await Deno.makeTempDir({ prefix: "records-" });
      try {
        expect(await recordsInDirectory(directory)).toEqual([]);
      } finally {
        await Deno.remove(directory, { recursive: true });
      }
    });
  });

  describe("reportsFromArtifacts()", () => {
    // A share of a run that could not be read would otherwise read as a
    // share the run did not run, and a report built on that withdraws
    // one an earlier attempt correctly made.
    it("says nothing at all when one artifact could not be read", async () => {
      const original = globalThis.fetch;
      const log = console.log;
      const lines: string[] = [];
      globalThis.fetch =
        (() =>
          Promise.resolve(new Response("no", { status: 500 }))) as typeof fetch;
      console.log = (line: string) => lines.push(line);
      try {
        expect(
          await github.reportsFromArtifacts(41, [{
            id: 1,
            name: "test-records-Test",
            size_in_bytes: 1,
            expired: false,
          }]),
        ).toBeUndefined();
      } finally {
        globalThis.fetch = original;
        console.log = log;
      }
      expect(lines).toEqual([
        "Run 41: an artifact could not be read, so what it ran is not known.",
      ]);
    });

    it("throws what a read throws, as itself", async () => {
      const original = globalThis.fetch;
      globalThis.fetch = (() =>
        Promise.resolve(
          new Response("no", {
            status: 403,
            headers: { "x-ratelimit-remaining": "0" },
          }),
        )) as typeof fetch;
      try {
        await expect(github.reportsFromArtifacts(41, [{
          id: 1,
          name: "test-records-Test",
          size_in_bytes: 1,
          expired: false,
        }])).rejects.toThrow("GitHub artifact download 403");
      } finally {
        globalThis.fetch = original;
      }
    });

    it("returns each attempt's records apart, the coverage upload's among them", async () => {
      // A lane re-run is two artifacts, and what one attempt excused is
      // only an excusal of what that attempt failed. The coverage upload
      // carries the record of each coverage gate the run judged.

      const gate = {
        line: "record" as const,
        test: {
          k: "gate",
          s: "bakery",
          n: "coverage-gate workspace-unit/runtime/bakery",
        },
        outcome: "fail" as const,
        durationMs: 3,
      };
      const zips: Record<number, Uint8Array> = {
        5: await recordsZip([excusing("kneads"), record("kneads", "fail")]),
        7: await recordsZip([record("kneads", "fail")]),
        9: await recordsZip([gate]),
      };
      const original = globalThis.fetch;
      globalThis.fetch = ((input: string | URL | Request) => {
        const url = typeof input === "string" ? input : input.toString();
        const id = Number(url.match(/artifacts\/(\d+)\/zip/)![1]);
        return Promise.resolve(
          new Response(zips[id]! as BodyInit, { status: 200 }),
        );
      }) as typeof fetch;
      const upload = (id: number, name: string) => ({
        id,
        name,
        size_in_bytes: 1,
        expired: false,
      });
      try {
        expect(
          await github.reportsFromArtifacts(41, [
            upload(5, "test-records-lane-a1"),
            upload(7, "test-records-lane-a2"),
            upload(9, "test-records-coverage-a2"),
          ]),
        ).toEqual([
          [excusing("kneads"), record("kneads", "fail")],
          [record("kneads", "fail")],
          [gate],
        ]);
      } finally {
        globalThis.fetch = original;
      }
    });
  });

  describe("firstCoverageAt()", () => {
    /**
     * Answers GitHub's API as a store holding, at commit `abc`, one push
     * run whose artifacts are `uploads`, with `zips` behind them.
     */
    function answering(
      uploads: { id: number; name: string }[],
      zips: Record<number, Uint8Array>,
      asked: string[],
      earliest = "completed",
    ): typeof fetch {
      return ((input: string | URL | Request) => {
        const url = typeof input === "string" ? input : input.toString();
        asked.push(url);
        if (
          url.includes("/workflows/") &&
          new URL(url).searchParams.get("page") !== "1"
        ) {
          return Promise.resolve(Response.json({ workflow_runs: [] }));
        }
        if (url.includes("/workflows/")) {
          // Newest first, as GitHub lists them: a later push of the same
          // commit, and the run that measured it first.
          return Promise.resolve(Response.json({
            workflow_runs: url.includes("head_sha=abc")
              ? [
                { id: 4, created_at: "2026-09-02T00:00:00Z" },
                { id: 3, created_at: "2026-09-01T00:00:00Z" },
                {
                  id: 2,
                  created_at: "2026-08-31T00:00:00Z",
                  status: earliest,
                },
              ]
              : [],
          }));
        }
        const run = Number(url.match(/runs\/(\d+)\/artifacts/)?.[1]);
        if (!Number.isNaN(run)) {
          // The earliest run uploaded no coverage: it was cancelled first,
          // or is still going.
          const held = run === 2 ? [] : run === 4 ? [uploads[0]!] : uploads;
          return Promise.resolve(Response.json({
            total_count: held.length,
            artifacts: held.map((upload) => ({
              ...upload,
              size_in_bytes: 1,
              expired: false,
            })),
          }));
        }
        const id = Number(url.match(/artifacts\/(\d+)\/zip/)?.[1]);
        return Promise.resolve(
          zips[id] === undefined
            ? new Response("missing", { status: 404 })
            : new Response(zips[id] as BodyInit, { status: 200 }),
        );
      }) as typeof fetch;
    }

    it("reads the first coverage upload of the earliest push run to make one", async () => {
      // A re-run uploads again, and so does a later push of the commit, and
      // every reader takes the first, so that all of them read the same
      // figures however often the commit is run.

      const figures = (uncovered: number) => ({
        groups: new Map(),
        sets: new Map([["workspace-unit/runtime/bakery", uncovered]]),
        cold: false,
      });
      const zips: Record<number, Uint8Array> = {
        5: await recordsZip(coverageRecords(figures(4))),
        9: await recordsZip(coverageRecords(figures(6))),
      };
      const asked: string[] = [];
      const original = globalThis.fetch;
      globalThis.fetch = answering(
        [
          { id: 9, name: "test-records-coverage-a2" },
          { id: 7, name: "test-records-tests-1-a1" },
          { id: 5, name: "test-records-coverage-a1" },
        ],
        zips,
        asked,
      );
      try {
        expect(await github.firstCoverageAt("abc")).toEqual({
          figures: figures(4),
          startedAt: "2026-09-01T00:00:00Z",
        });
      } finally {
        globalThis.fetch = original;
      }
      // The run is looked up whatever its status: its coverage is uploaded
      // before it finishes.
      expect(asked[0]).toContain("event=push");
      expect(asked[0]).not.toContain("status=");
      // Three runs are fewer than a page holds, so one page was read.
      expect(asked.filter((url) => url.includes("/workflows/"))).toHaveLength(
        1,
      );
    });

    it("reads every page of the runs at a commit", async () => {
      // A full page of runs that uploaded nothing, and on the next page the
      // earliest run, which did.

      const zip = await recordsZip(coverageRecords({
        groups: new Map(),
        sets: new Map([["workspace-unit/runtime/bakery", 4]]),
        cold: false,
      }));
      const original = globalThis.fetch;
      globalThis.fetch = ((input: string | URL | Request) => {
        const url = typeof input === "string" ? input : input.toString();
        if (url.includes("/workflows/")) {
          const page = new URL(url).searchParams.get("page");
          const runs = page === "1"
            ? Array.from({ length: 100 }, (_, at) => ({
              id: 100 + at,
              created_at: "2026-09-02T00:00:00Z",
              status: "completed",
            }))
            : page === "2"
            ? [{ id: 3, created_at: "2026-09-01T00:00:00Z" }]
            : [];
          return Promise.resolve(Response.json({ workflow_runs: runs }));
        }
        const run = Number(url.match(/runs\/(\d+)\/artifacts/)?.[1]);
        if (!Number.isNaN(run)) {
          const artifacts = run === 3
            ? [{
              id: 5,
              name: "test-records-coverage-a1",
              size_in_bytes: 1,
              expired: false,
            }]
            : [];
          return Promise.resolve(Response.json({
            total_count: artifacts.length,
            artifacts,
          }));
        }
        return Promise.resolve(new Response(zip as BodyInit, { status: 200 }));
      }) as typeof fetch;
      try {
        expect((await github.firstCoverageAt("abc"))?.startedAt)
          .toBe("2026-09-01T00:00:00Z");
      } finally {
        globalThis.fetch = original;
      }
    });

    it("waits for an earlier run still going rather than read a later one", async () => {
      // The earliest run may yet upload, and once it has, every reader
      // reads its figures; a later run's in the meantime would disagree.

      const zips: Record<number, Uint8Array> = {
        5: await recordsZip(coverageRecords({
          groups: new Map(),
          sets: new Map([["workspace-unit/runtime/bakery", 4]]),
          cold: false,
        })),
      };
      const original = globalThis.fetch;
      globalThis.fetch = answering(
        [{ id: 5, name: "test-records-coverage-a1" }],
        zips,
        [],
        "in_progress",
      );
      try {
        expect(await github.firstCoverageAt("abc")).toBeUndefined();
      } finally {
        globalThis.fetch = original;
      }
    });

    it("finds nothing where the first coverage upload cannot be read", async () => {
      const original = globalThis.fetch;
      globalThis.fetch = answering(
        [{ id: 5, name: "test-records-coverage-a1" }],
        {},
        [],
      );
      try {
        expect(await github.firstCoverageAt("abc")).toBeUndefined();
      } finally {
        globalThis.fetch = original;
      }
    });

    it("finds nothing where the run has uploaded no coverage yet", async () => {
      const original = globalThis.fetch;
      globalThis.fetch = answering(
        [{ id: 7, name: "test-records-tests-1-a1" }],
        {},
        [],
      );
      try {
        expect(await github.firstCoverageAt("abc")).toBeUndefined();
        expect(await github.firstCoverageAt("def")).toBeUndefined();
      } finally {
        globalThis.fetch = original;
      }
    });
  });

  describe("coverageOfRun()", () => {
    it("returns the figures of the newest coverage upload", async () => {
      // Two attempts' uploads, listed oldest first: the re-run found the
      // compile cache warm where the first had not.
      const zips: Record<number, Uint8Array> = {
        9: await recordsZip(coverageRecords({
          groups: new Map([["workspace", 900]]),
          sets: new Map(),
          cold: false,
        })),
        5: await recordsZip(coverageRecords({
          groups: new Map([["workspace", 1000]]),
          sets: new Map(),
          cold: true,
        })),
      };
      const original = globalThis.fetch;
      globalThis.fetch = ((input: string | URL | Request) => {
        const url = typeof input === "string" ? input : input.toString();
        const id = Number(url.match(/artifacts\/(\d+)\/zip/)![1]);
        return Promise.resolve(
          new Response(zips[id]! as BodyInit, { status: 200 }),
        );
      }) as typeof fetch;
      const upload = (id: number, name: string) => ({
        id,
        name,
        size_in_bytes: 1,
        expired: false,
      });
      try {
        expect(
          await github.coverageOfRun([
            upload(5, "test-records-coverage-a1"),
            upload(7, "test-records-check-a2"),
            upload(9, "test-records-coverage-a2"),
          ]),
        ).toEqual({
          groups: new Map([["workspace", 900]]),
          sets: new Map(),
          cold: false,
        });
      } finally {
        globalThis.fetch = original;
      }
    });

    it("returns no figure for a run with no coverage upload", async () => {
      expect(await github.coverageOfRun([])).toEqual({
        groups: new Map(),
        sets: new Map(),
        cold: false,
      });
    });
  });

  describe("main()", () => {
    const here = workflowRun({ id: 1, head_sha: "a".repeat(40) });
    const there = workflowRun({
      id: 2,
      head_sha: "c".repeat(40),
      html_url: "https://ci/run/2",
    });
    const world = (fields: Partial<World> = {}): World => ({
      runs: [here, there],
      records: {
        1: [record("kneads", "fail"), record("proves", "pass")],
        2: [record("kneads", "pass"), record("proves", "pass")],
      },
      subject: "fix(oven): hold the temperature (#7008)",
      comments: [],
      ...fields,
    });

    /** Runs `body` with `console.log` and `console.error` captured. */
    async function capturing(body: () => Promise<number>) {
      const out: string[] = [];
      const log = console.log;
      const error = console.error;
      console.log = (line: string) => out.push(line);
      console.error = (line: string) => out.push(line);
      try {
        return { code: await body(), out };
      } finally {
        console.log = log;
        console.error = error;
      }
    }

    it("returns 1 and says the token is required without one", async () => {
      expect(
        await capturing(() =>
          main([], { repository: BAKERY, env: () => undefined, git: NO_GIT })
        ),
      ).toEqual({
        code: 1,
        out: ["GITHUB_TOKEN is required."],
      });
    });

    it("returns 0 and annotates the run when the reporter stops", async () => {
      const env: Record<string, string> = {
        GITHUB_TOKEN: "token",
        MAIN_REPORT_RUN_ID: "not-a-run",
      };
      expect(
        await capturing(() =>
          main([], {
            repository: BAKERY,
            root: ROOT,
            env: (name) => env[name],
            git: NO_GIT,
          })
        ),
      ).toEqual({
        code: 0,
        out: [
          "::warning title=Run report::Error: MAIN_REPORT_RUN_ID is not a " +
          "run id: not-a-run",
        ],
      });
    });

    it("returns 0 and reports on nothing where no event names a run", async () => {
      const env: Record<string, string> = { GITHUB_TOKEN: "token" };
      expect(
        await capturing(() =>
          main(["--dry-run"], {
            repository: BAKERY,
            root: ROOT,
            env: (name) => env[name],
            git: NO_GIT,
          })
        ),
      ).toEqual({
        code: 0,
        out: ["Nothing to report on: no run in the event."],
      });
    });

    it("posts to the repository the environment says hosts the run", async () => {
      const written = await reporting(world(), false, {
        GITHUB_REPOSITORY: "someone/bakery-fork",
      });
      expect(written.map((request) => request.url)).toEqual([
        "https://api.github.com/repos/someone/bakery-fork/issues/7008/comments",
      ]);
    });

    it("posts what the run found that the pull request's run could not", async () => {
      const written = await reporting(world());
      expect(written.length).toBe(1);
      expect(written[0]!.method).toBe("POST");
      expect(written[0]!.url).toBe(
        "https://api.github.com/repos/commonfabric/bakery/issues/7008/comments",
      );
      expect(written[0]!.body).toContain("Failing for the first time");
      expect(written[0]!.body).toContain("[unit] bakery: kneads");
      expect(written[0]!.body).toContain("aaaaaaaaaaaa");
    });

    it("prints what it would say and writes nothing on a dry run", async () => {
      expect(await reporting(world(), true)).toEqual([]);
    });

    it("writes nothing when the two runs agree", async () => {
      expect(
        await reporting(world({
          records: {
            1: [record("kneads", "pass")],
            2: [record("kneads", "pass")],
          },
        })),
      ).toEqual([]);
    });

    // A re-run that clears every note withdraws what the earlier attempt
    // said, rather than leaving it standing.
    it("withdraws a report an earlier attempt left", async () => {
      const written = await reporting(world({
        records: {
          1: [record("kneads", "pass")],
          2: [record("kneads", "pass")],
        },
        comments: [{
          body: `${MAIN_REPORT_MARKER}\nThe run found something.`,
          author: "github-actions[bot]",
        }],
      }));
      expect(written.length).toBe(1);
      expect(written[0]!.method).toBe("PATCH");
      expect(written[0]!.body).toContain("no longer holds");
    });

    it("writes nothing for a commit with no pull request behind it", async () => {
      expect(
        await reporting(world({
          subject: "fix(oven): hold the temperature",
        })),
      ).toEqual([]);
    });

    // A number in a subject may name an issue, and an issue takes
    // comments the same way a pull request does.
    it("writes nothing when the number is not a pull request", async () => {
      expect(await reporting(world({ pullRequest: false }))).toEqual([]);
    });

    it("writes nothing for a run that is not a push to the branch", async () => {
      expect(
        await reporting(world({
          runs: [workflowRun({ id: 1, event: "pull_request" }), there],
        })),
      ).toEqual([]);
    });

    it("writes nothing when the parent commit has no finished run", async () => {
      expect(await reporting(world({ runs: [here] }))).toEqual([]);
    });

    it("writes nothing when a run recorded nothing", async () => {
      expect(await reporting(world({ records: { 1: [], 2: [] } }))).toEqual([]);
    });

    // A share of a run that could not be read would read as a share the
    // run did not run, so nothing is concluded from it at all.
    it("writes nothing when a run's artifact could not be read", async () => {
      expect(await reporting(world({ unreadable: 1 }))).toEqual([]);
    });

    it("carries the coverage the two runs measured", async () => {
      const written = await reporting(world({
        records: {
          1: [record("kneads", "pass")],
          2: [record("kneads", "pass")],
        },
        uncovered: {
          1: { workspace: 1000, "runtime/bakery": 40 },
          2: { workspace: 900, "runtime/bakery": 10 },
        },
      }));
      expect(written.length).toBe(1);
      expect(written[0]!.body).toContain("Coverage debt");
      expect(written[0]!.body).toContain("from 900 to 1000");
      expect(written[0]!.body).toContain("`runtime/bakery`: 10 to 40");
    });

    it("says what the pull request's own run did where the store holds it", async () => {
      const written = await reporting(world({
        theirRecords: [record("kneads", "pass")],
      }));
      expect(written[0]!.body).toContain(
        "This pull request ran it, and it passed there",
      );
    });

    it("says nothing about whether the pull request's own run ran the test where the store holds none of its records", async () => {
      // The pull request's run is there to be found, and the relay has not
      // shipped what it recorded, so no manifest is resolved for it either.

      const resolved: string[] = [];
      const written = await reporting(world({
        suites,
        theirRun: true,
        manifests: { "2026-09-07T05:00:00.000Z": { manifest } },
        resolved,
      }));
      expect(resolved).toEqual([]);
      expect(written[0]!.body).toContain(
        "The pull request's own run could not be read, so there is nothing " +
          "to say about whether it ran this test.",
      );
      expect(written[0]!.body).not.toContain(
        "This pull request did not run it",
      );
    });

    describe("the manifest the pull request's own run resolved", () => {
      // The pull request's run tested the merge `d…`, made at half past
      // five, and ran `proves` and not `kneads`. Its branch tip `b…` was
      // made at five. The manifest holding `kneads` back was published
      // between the two, so only the merge's moment finds it.

      const merge = "d".repeat(40);

      const theirs = (fields: Partial<World> = {}): World =>
        world({
          suites,
          theirRecords: [
            tested(merge),
            laneMeasurement,
            record("proves", "pass"),
          ],
          committed: {
            [merge]: "2026-09-07T05:30:00Z",
            ["b".repeat(40)]: "2026-09-07T05:00:00Z",
          },
          manifests: {
            "2026-09-07T05:30:00.000Z": { manifest },
          },
          ...fields,
        });

      it("resolves it at the moment the merge that run tested was made", async () => {
        const written = await reporting(theirs());
        expect(written[0]!.body).toContain("too flaky to judge a change by");
      });

      it("never resolves it at the moment the branch tip was made", async () => {
        const written = await reporting(theirs({
          manifests: { "2026-09-07T05:00:00.000Z": { manifest } },
        }));
        expect(written[0]!.body).not.toContain("too flaky");
        expect(written[0]!.body).toContain(
          "This pull request did not run it, and there is no manifest to " +
            "say why.",
        );
      });

      it("says the run did not run the test where the merge's date cannot be read", async () => {
        const written = await reporting(theirs({
          committed: { [merge]: null },
        }));
        expect(written[0]!.body).not.toContain("too flaky");
        expect(written[0]!.body).toContain(
          "This pull request did not run it, and there is no manifest to " +
            "say why.",
        );
      });

      it("says the run did not run the test where its records name no one merge", async () => {
        const written = await reporting(theirs({
          theirRecords: [
            tested(merge),
            laneMeasurement,
            record("proves", "pass"),
            tested("e".repeat(40)),
            record("proves", "pass"),
          ],
          committed: {
            [merge]: "2026-09-07T05:30:00Z",
            ["e".repeat(40)]: "2026-09-07T05:30:00Z",
          },
        }));
        expect(written[0]!.body).toContain(
          "This pull request did not run it, and there is no manifest to " +
            "say why.",
        );
      });

      it("says the run did not run the test where that run did not run in lanes", async () => {
        // A run of the jobs that ran every test in a fixed arrangement
        // chose nothing, so no manifest says why it did not run a test.

        const written = await reporting(theirs({
          theirRecords: [tested(merge), record("proves", "pass")],
        }));
        expect(written[0]!.body).not.toContain("too flaky");
        expect(written[0]!.body).toContain(
          "This pull request did not run it, and there is no manifest to " +
            "say why.",
        );
      });

      it("says the run did not run the test where the labels ask for no run that can be read", async () => {
        const written = await reporting(theirs({
          labels: ["ci: full", "ci: 2x"],
        }));
        expect(written[0]!.body).not.toContain("too flaky");
        expect(written[0]!.body).toContain(
          "This pull request did not run it, and there is no manifest to " +
            "say why.",
        );
      });

      describe("a test renamed after the manifest was published", () => {
        // The runs record `kneads` as `kneads the dough`, and the manifest
        // holding it back predates the rename.

        const renamed = (aliases: string) =>
          reporting(theirs({
            records: {
              1: [record("kneads the dough", "fail"), record("proves", "pass")],
              2: [record("kneads the dough", "pass"), record("proves", "pass")],
            },
            aliases,
          }));

        it("reads the manifest under the checkout's alias lines", async () => {
          const written = await renamed(RENAMED);
          expect(written[0]!.body).toContain("[unit] bakery: kneads the dough");
          expect(written[0]!.body).toContain("too flaky to judge a change by");
        });

        it("reads the manifest's old name where no alias line renames it", async () => {
          const written = await renamed(NO_ALIASES);
          expect(written[0]!.body).toContain("[unit] bakery: kneads the dough");
          expect(written[0]!.body).not.toContain("too flaky");
        });
      });

      describe("a measured set whose coverage rose", () => {
        // The change reaches `runtime/bakery`, whose one measured set
        // carries 10 uncovered lines at the parent and 40 here.

        const measured: Suite = {
          ...suites[0]!,
          measured: [{
            member: "runtime/bakery",
            reachedBy: ["runtime/bakery/"],
            units: [bakeryUnit],
          }],
        };
        const gate = {
          k: "gate",
          s: "bakery",
          n: "coverage-gate workspace-unit/runtime/bakery",
        };

        /**
         * The report where the manifest scores the set's gate in and the
         * pull request carries `labels`.
         */
        const rising = (labels: readonly string[]) =>
          reporting(theirs({
            suites: [measured, coverageGateSuite([measured], BAKERY_MEMBERS)],
            labels,
            manifests: {
              "2026-09-07T05:30:00.000Z": {
                manifest: {
                  ...manifest,
                  entries: [
                    ...manifest.entries,
                    sampleEntry(gate, {
                      suite: "coverage-gate",
                      unit: "workspace-unit/runtime/bakery",
                      score: 0.9,
                    }),
                  ],
                },
              },
            },
            uncovered: {
              1: { "runtime/bakery": 40 },
              2: { "runtime/bakery": 10 },
            },
            setsUncovered: {
              1: { "workspace-unit/runtime/bakery": 40 },
              2: { "workspace-unit/runtime/bakery": 10 },
            },
          }));

        it("says the plan chose the set's gate where the run chose by score", async () => {
          const written = await rising([]);
          expect(written[0]!.body).toContain(
            "The plan for the pull request chose this set's gate",
          );
          expect(written[0]!.body).not.toContain(
            "did not choose the set's coverage gate",
          );
        });

        it("says the plan did not choose the set's gate where the labels asked for nothing chosen by score", async () => {
          const written = await rising(["ci: 0x"]);
          expect(written[0]!.body).toContain(
            "the plan for its pull request did not choose the set's " +
              "coverage gate",
          );
          expect(written[0]!.body).not.toContain(
            "The plan for the pull request chose this set's gate",
          );
        });
      });
    });

    describe("a test the run did not fail for", () => {
      // The run under report ran in lanes, and a lane recorded excusing
      // `kneads`, whose three runs failed here where its three runs at the
      // parent passed. The manifest resolved at the moment the commit was
      // made carries the store's counts for it.

      /** The moment the commit under report was made, in UTC. */
      const madeAt = "2026-09-07T06:30:00.000Z";

      /**
       * The run under report's records, with or without the excusal, naming
       * `kneads` as `name`.
       */
      const here = (excused: boolean, name = "kneads"): TestRecord[] => [
        laneMeasurement,
        ...(excused ? [excusing(name)] : []),
        record(name, "fail"),
        record(name, "fail"),
        record(name, "fail"),
        record("proves", "pass"),
      ];

      const laned = (fields: Partial<World> = {}): World =>
        world({
          records: {
            1: here(true),
            2: [
              record("kneads", "pass"),
              record("kneads", "pass"),
              record("kneads", "pass"),
              record("proves", "pass"),
            ],
          },
          suites,
          manifests: { [madeAt]: { manifest } },
          committed: { ["a".repeat(40)]: "2026-09-07T08:30:00+02:00" },
          ...fields,
        });

      it("reports it as a known flaky test the run was not failed by", async () => {
        const written = await reporting(laned());
        expect(written.length).toBe(1);
        const body = written[0]!.body!;
        expect(body).toContain("A known flaky test that failed every time");
        expect(body).toContain(
          "failed all 3 of its runs at this commit and passed all 3 of its " +
            "runs at the commit before",
        );
        expect(body).toContain("disagree with itself 20 times in 20 runs");
        expect(body).not.toContain("Failing for the first time");
      });

      it("reports a first failure where the run did not run in lanes", async () => {
        // Excusing a failure is a lane's decision, so a run with no lane
        // in it failed for everything that failed in it.

        const written = await reporting(laned({
          records: { ...laned().records, 1: here(false).slice(1) },
        }));
        expect(written[0]!.body).toContain("Failing for the first time");
        expect(written[0]!.body).not.toContain("known flaky test");
      });

      it("reports a first failure where the lane recorded excusing nothing", async () => {
        // A lane withdraws an excusal from a batch that did not account
        // for everything it was asked to run that the tree holds, and
        // fails the run for it, whatever the manifest holds back.

        const written = await reporting(laned({
          records: { ...laned().records, 1: here(false) },
        }));
        expect(written[0]!.body).toContain("Failing for the first time");
        expect(written[0]!.body).not.toContain("known flaky test");
      });

      it("reads no manifest for the run where no note needs its counts", async () => {
        const resolved: string[] = [];
        await reporting(laned({
          records: { ...laned().records, 1: here(false) },
          resolved,
        }));
        expect(resolved).toEqual([]);
        await reporting(laned({ resolved }));
        expect(resolved).toEqual([madeAt]);
      });

      describe("a test renamed after the manifest was published", () => {
        // The runs record `kneads` as `kneads the dough`, and the manifest
        // carrying its counts predates the rename.

        const renamed = (aliases: string) =>
          reporting(laned({
            records: {
              1: here(true, "kneads the dough"),
              2: [
                record("kneads the dough", "pass"),
                record("kneads the dough", "pass"),
                record("kneads the dough", "pass"),
                record("proves", "pass"),
              ],
            },
            aliases,
          }));

        it("labels the note with the counts the manifest keeps under the old name", async () => {
          const written = await renamed(RENAMED);
          expect(written[0]!.body).toContain("[unit] bakery: kneads the dough");
          expect(written[0]!.body).toContain(
            "disagree with itself 20 times in 20 runs",
          );
        });

        it("posts the note without counts where no alias line renames it", async () => {
          const written = await renamed(NO_ALIASES);
          expect(written[0]!.body).toContain(
            "A known flaky test that failed every time",
          );
          expect(written[0]!.body).not.toContain("disagree with itself");
        });
      });

      describe("posts the note without the store's counts", () => {
        // The counts label the note, and nothing about the note rests on
        // them, so a manifest that cannot be read costs the label alone.

        /** What the run posts, which must be the note with no counts. */
        async function uncounted(fields: Partial<World>): Promise<string> {
          const written = await reporting(laned(fields));
          const body = written[0]!.body!;
          expect(body).toContain("A known flaky test that failed every time");
          expect(body).not.toContain("disagree with itself");
          return body;
        }

        it("where no manifest was published", async () => {
          await uncounted({ manifests: {} });
        });

        it("where the store could not be asked", async () => {
          await uncounted({
            manifests: {
              [madeAt]: {
                absent: "the listing was refused",
                unreachable: true,
              },
            },
          });
        });

        it("where GitHub will not say when the commit was made", async () => {
          await uncounted({ committed: { ["a".repeat(40)]: null } });
        });

        it("where the commit carries no usable date", async () => {
          await uncounted({ committed: { ["a".repeat(40)]: "whenever" } });
        });
      });
    });
  });

  describe("pullRequestFacts()", () => {
    /** Answers the pull request and commit lookups however a case says. */
    async function asking(
      answer: (url: string) => Response,
    ): Promise<PullRequestFacts | "absent" | undefined> {
      const original = globalThis.fetch;
      globalThis.fetch = ((input: string | URL | Request) =>
        Promise.resolve(
          answer(typeof input === "string" ? input : input.toString()),
        )) as typeof fetch;
      try {
        return await github.pullRequestFacts(7008);
      } finally {
        globalThis.fetch = original;
      }
    }

    it("gives the branch tip and the labels", async () => {
      expect(
        await asking(() =>
          Response.json({
            head: { sha: "b".repeat(40) },
            labels: [{ name: "ci: 2x" }, { name: "bug" }],
          })
        ),
      ).toEqual({ head: "b".repeat(40), labels: ["ci: 2x", "bug"] });
      expect(
        await asking(() => Response.json({ head: { sha: "c".repeat(40) } })),
      ).toEqual({ head: "c".repeat(40), labels: [] });
    });

    // A number in a commit subject may name an issue, and an issue takes
    // comments the same way a pull request does.
    it("says the number is not a pull request when there is none", async () => {
      expect(
        await asking(() =>
          new Response("no", { status: 404, statusText: "Not Found" })
        ),
      ).toBe("absent");
    });

    it("gives nothing when the interface could not answer", async () => {
      expect(
        await asking(() =>
          new Response("no", { status: 401, statusText: "Unauthorized" })
        ),
      ).toBeUndefined();
    });
  });

  describe("committedAt()", () => {
    /** Answers the commit lookup however a case says. */
    async function asking(answer: Response): Promise<string | undefined> {
      const original = globalThis.fetch;
      globalThis.fetch = (() => Promise.resolve(answer)) as typeof fetch;
      try {
        return await github.committedAt("d".repeat(40));
      } finally {
        globalThis.fetch = original;
      }
    }

    it("gives the moment the commit was made, in UTC", async () => {
      expect(
        await asking(Response.json({
          commit: { committer: { date: "2026-09-07T07:30:00+02:00" } },
        })),
      ).toBe("2026-09-07T05:30:00.000Z");
    });

    it("gives nothing when the commit carries no usable date", async () => {
      expect(
        await asking(Response.json({
          commit: { committer: { date: "whenever" } },
        })),
      ).toBeUndefined();
    });

    it("gives nothing when the interface could not find the commit", async () => {
      expect(
        await asking(
          new Response("no", { status: 422, statusText: "Unprocessable" }),
        ),
      ).toBeUndefined();
    });
  });

  describe("runUnderReport()", () => {
    /** Runs the reporter with MAIN_REPORT_RUN_ID set to this. */
    async function withOverride(id: string): Promise<Recorded[]> {
      return await reporting(
        {
          runs: [
            workflowRun({
              id: 9,
              head_sha: "a".repeat(40),
              html_url: "https://ci/run/9",
            }),
            workflowRun({ id: 2, head_sha: "c".repeat(40) }),
          ],
          records: {
            9: [record("kneads", "fail")],
            2: [record("kneads", "pass")],
          },
          subject: "fix(oven): hold the temperature (#7008)",
          comments: [],
        },
        false,
        { MAIN_REPORT_RUN_ID: id },
      );
    }

    // The run to report on is named by a person, and a value that names
    // no run would otherwise fall through to the event's.
    it("refuses a run selector that is not a run id", async () => {
      await expect(withOverride("not-a-run")).rejects.toThrow(
        "MAIN_REPORT_RUN_ID is not a run id",
      );
    });

    it("reports on the run its selector names", async () => {
      const written = await withOverride("9");
      expect(written.length).toBe(1);
      expect(written[0]!.body).toContain("https://ci/run/9");
      expect(written[0]!.body).toContain("[unit] bakery: kneads");
    });
  });

  describe("GitHubRepository", () => {
    /**
     * Asks GitHub for a run, a run's coverage, a pull request, and a
     * commit, and posts a report, in the environment `env` gives, and
     * returns every request made, by its address and the authorization it
     * carried.
     */
    async function asked(
      env: Readonly<Record<string, string>>,
    ): Promise<{ url: string; authorization: string | null }[]> {
      const requests: { url: string; authorization: string | null }[] = [];
      const zip = await coverageZip({ "runtime/bakery": 4 });
      const original = globalThis.fetch;
      globalThis.fetch =
        ((input: string | URL | Request, init?: RequestInit) => {
          const url = typeof input === "string" ? input : input.toString();
          requests.push({
            url,
            authorization: new Headers(init?.headers).get("Authorization"),
          });
          if (url.endsWith("/zip")) {
            return Promise.resolve(
              new Response(zip as BodyInit, { status: 200 }),
            );
          }
          return Promise.resolve(Response.json(
            url.includes("/comments?") ? [] : {
              workflow_runs: [],
              total_count: 1,
              artifacts: [{
                id: 5,
                name: "test-records-coverage-a1",
                size_in_bytes: 1,
                expired: false,
              }],
              head: { sha: "b".repeat(40) },
              commit: { committer: { date: "2026-09-07T05:00:00Z" } },
            },
          ));
        }) as typeof fetch;
      try {
        const hosted = new GitHubRepository(BAKERY, (name) => env[name]);
        await hosted.runAt("a".repeat(40), "push");
        expect((await hosted.coverageOfRun(await hosted.artifacts(7))).groups)
          .toEqual(new Map([["runtime/bakery", 4]]));
        await hosted.pullRequestFacts(7008);
        await hosted.committedAt("a".repeat(40));
        await hosted.postReport(7008, "the report");
      } finally {
        globalThis.fetch = original;
      }
      return requests;
    }

    it("asks about the repository the environment says hosts the run", async () => {
      // A fork's own runs are hosted in the fork, so they read and comment
      // there.

      const requests = await asked({
        GITHUB_REPOSITORY: "someone/bakery-fork",
      });
      expect(requests.length).toBe(7);
      for (const { url } of requests) {
        expect(url).toMatch(
          /^https:\/\/api\.github\.com\/repos\/someone\/bakery-fork\//,
        );
      }
    });

    it("asks about the repository itself where the environment names no host", async () => {
      for (const env of [{}, { GITHUB_REPOSITORY: "" }]) {
        const requests = await asked(env);
        expect(requests.length).toBe(7);
        for (const { url } of requests) {
          expect(url).toMatch(
            /^https:\/\/api\.github\.com\/repos\/commonfabric\/bakery\//,
          );
        }
      }
    });

    it("sends the token the environment gives with every request", async () => {
      const requests = await asked({ GITHUB_TOKEN: "the-token" });
      expect(requests.length).toBe(7);
      for (const { authorization } of requests) {
        expect(authorization).toBe("Bearer the-token");
      }
    });
  });

  describe("postReport()", () => {
    const body = `${MAIN_REPORT_MARKER}\nThe run found this.`;

    it("posts when the pull request carries no report yet", async () => {
      const written = await posting("postReport", body, [
        { body: "a review comment", author: "somebody" },
      ]);
      expect(written.length).toBe(1);
      expect(written[0]!.method).toBe("POST");
      expect(written[0]!.body).toBe(body);
    });

    it("edits the report already there rather than adding another", async () => {
      // It is actionable and it ends: the same thing recurring edits the
      // comment that is there rather than adding another beside it.

      const written = await posting("postReport", body, [
        { body: "a review comment", author: "somebody" },
        {
          body: `${MAIN_REPORT_MARKER}\nThe run found something else.`,
          author: "github-actions[bot]",
        },
      ]);
      expect(written.length).toBe(1);
      expect(written[0]!.method).toBe("PATCH");
      expect(written[0]!.url).toContain("/issues/comments/2");
      expect(written[0]!.body).toBe(body);
    });

    it("writes nothing when the report already says this", async () => {
      expect(
        await posting("postReport", body, [{
          body,
          author: "github-actions[bot]",
        }]),
      )
        .toEqual([]);
    });

    // The token this runs under may edit any comment on the pull request,
    // so a person quoting the marker must not have their comment
    // overwritten with the report.
    // Every review app on a pull request writes as a bot as well, so
    // matching on the login rather than on being one is what keeps this
    // from overwriting theirs.
    it("leaves another author's comment alone however it quotes the marker", async () => {
      const written = await posting("postReport", body, [
        {
          body: `Look at ${MAIN_REPORT_MARKER} in the source`,
          author: "somebody",
        },
        {
          body: `A review app quoting ${MAIN_REPORT_MARKER}`,
          author: "some-review-app[bot]",
        },
      ]);
      expect(written.length).toBe(1);
      expect(written[0]!.method).toBe("POST");
    });
  });

  describe("withdrawReport()", () => {
    const withdrawal = `${MAIN_REPORT_MARKER}\nNothing to report.`;

    it("replaces a report an earlier attempt left standing", async () => {
      const written = await posting("withdrawReport", withdrawal, [
        {
          body: `${MAIN_REPORT_MARKER}\nThe run found something.`,
          author: "github-actions[bot]",
        },
      ]);
      expect(written.length).toBe(1);
      expect(written[0]!.method).toBe("PATCH");
      expect(written[0]!.body).toBe(withdrawal);
    });

    it("writes nothing when there is no report to withdraw", async () => {
      expect(
        await posting("withdrawReport", withdrawal, [
          { body: "a review comment", author: "somebody" },
        ]),
      ).toEqual([]);
    });
  });
});
