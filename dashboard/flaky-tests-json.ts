/**
 * The tests held back as flaky, as JSON, for an agent or a script setting
 * out to fix one, and the requests by which an agent that has fixed one
 * says so (`flaky-fixes.ts`). It reports what the test selection page's
 * flaky table shows, and the runs each test disagreed across, from the
 * newest manifest the tiles are already reading, and asks GitHub only about
 * the failures of marked tests.
 *
 * Following the dashboard's values (README.md): it names tests and runs,
 * never people. A run made on a workstation is reported by where it was
 * made alone.
 */

import { z } from "zod";

import { describeFailure } from "@commonfabric/js-values/describe-failure";
import {
  type CiJob,
  type Manifest,
  type SeenRun,
  type TestFailure,
  type TestIdentity,
  testIdentityKey,
} from "@commonfabric/test-support/records";
import { type CiDataset, REPO } from "./config.ts";
import type { FixState, FixStates, FlakyFixes } from "./flaky-fixes.ts";
import { collectionSub } from "./test-selection-history.ts";
import {
  FLAKE_EXCLUSION_FALLBACK,
  FLAKE_WINDOW_FALLBACK_DAYS,
  flakyTests,
  type ManifestReader,
  numberDial,
} from "./test-selection-manifest.ts";

/** Where `dataset`'s flaky tests are served. */
export function flakyTestsJsonPath(dataset: CiDataset): string {
  return `/${dataset.name}/test-selection/flaky.json`;
}

/**
 * Where one of `dataset`'s tests is marked as fixed, and where a mark is
 * withdrawn.
 */
export function flakyFixesPath(dataset: CiDataset): string {
  return `/${dataset.name}/test-selection/flaky/fixes`;
}

/** Where a commit of `repo` is opened on GitHub. */
export function commitUrl(commit: string, repo: string): string {
  return `https://github.com/${repo}/commit/${encodeURIComponent(commit)}`;
}

/** Where a job's run attempt in `repo` is opened on GitHub. */
export function runUrl(ci: CiJob, repo: string): string {
  return `https://github.com/${repo}/actions/runs/${
    encodeURIComponent(ci.runId)
  }/attempts/${ci.runAttempt}`;
}

/** One run, with where to open it on GitHub when it has a page there. */
function runJson(run: SeenRun, repo: string) {
  const ci = run.ci;
  return {
    place: run.place,
    runId: ci?.runId ?? null,
    runAttempt: ci?.runAttempt ?? null,
    job: ci?.job ?? null,
    url: ci === undefined ? null : runUrl(ci, repo),
  };
}

/** One failure, with the run it was seen in. */
function failureJson(failure: TestFailure, repo: string) {
  return {
    day: failure.day,
    commit: failure.commit,
    seed: failure.seed ?? null,
    failed: runJson(failure.failed, repo),
  };
}

/** What became of the fix a test is marked with, or `null` for no mark. */
function fixJson(fix: FixState | undefined, repo: string) {
  if (fix === undefined) return null;
  return {
    commit: fix.commit,
    url: commitUrl(fix.commit, repo),
    markedAt: fix.markedAt,
    status: fix.status,
    failure: fix.failure === undefined ? null : failureJson(fix.failure, repo),
  };
}

/** The four parts of a test's identity. */
function namesJson(test: TestIdentity) {
  return {
    kind: test.k,
    member: test.s,
    name: test.n,
    variant: test.v ?? null,
  };
}

/**
 * What a reader of `dataset`'s tests, who may hold nothing else, is told of
 * marking the ones that have been fixed.
 */
function markingOf(dataset: CiDataset): string {
  return "A test whose `fix.status` is `tentative` is already fixed. " +
    "Once your fix of a test has merged, send a PUT to " +
    `${flakyFixesPath(dataset)} on this host, with the JSON body ` +
    `{"commit": "<full hash of the commit on main of ${dataset.repo}>", ` +
    '"tests": [<entries of `tests`>]}, so that the dashboard stops asking ' +
    'for it to be fixed. "Marking a flaky test as fixed" in ' +
    `dashboard/README.md of ${REPO} has the details.`;
}

/**
 * The body for one of `dataset`'s manifests, or for a store holding none,
 * with the fix each test is marked with.
 */
export function flakyTestsJson(
  dataset: CiDataset,
  manifest: Manifest | undefined,
  now: number,
  fixes: FixStates = new Map(),
) {
  const repo = dataset.repo;
  const generatedAt = new Date(now).toISOString();
  const marking = markingOf(dataset);
  if (manifest === undefined) {
    return { generatedAt, marking, manifest: null, tests: [] };
  }
  return {
    generatedAt,
    marking,
    manifest: {
      commit: manifest.commit,
      generatedAt: manifest.generatedAt,
      windowDays: numberDial(
        manifest.dials,
        "FLAKE_WINDOW_DAYS",
        FLAKE_WINDOW_FALLBACK_DAYS,
      ),
      exclusionRate: numberDial(
        manifest.dials,
        "FLAKE_EXCLUSION_RATE",
        FLAKE_EXCLUSION_FALLBACK,
      ),
    },
    tests: flakyTests(manifest).map(({ withheld, entry }) => ({
      ...namesJson(withheld.test),
      suite: withheld.suite,
      unit: entry?.unit ?? null,
      flakeShare: entry?.flakeRate ?? null,
      flakes: entry?.flakeEvidence?.flakes ?? null,
      runs: entry?.flakeEvidence?.runs ?? null,
      lastFailure: entry?.lastFailure ?? null,
      lastRun: entry?.lastRun ?? null,
      fix: fixJson(fixes.get(testIdentityKey(withheld.test)), repo),
      // Newest first, which is the order someone fixing the test opens
      // them in.
      disagreements: (entry?.disagreements ?? []).toReversed().map((
        held,
      ) => ({
        ...failureJson(held, repo),
        passed: held.passed === undefined
          ? null
          : runJson(held.passed, repo),
      })),
      mainFailures: (entry?.mainFailures ?? []).toReversed().map((held) =>
        failureJson(held, repo)
      ),
    })),
  };
}

/** Serves the body against the manifest the tiles are already reading. */
export async function flakyTestsResponse(
  dataset: CiDataset,
  read: ManifestReader,
  clock: () => number,
  fixes: FlakyFixes,
): Promise<Response> {
  const headers = { "cache-control": "no-store" };
  try {
    const manifest = await read();
    return Response.json(
      flakyTestsJson(
        dataset,
        manifest,
        clock(),
        manifest && await fixes.states(manifest),
      ),
      { headers },
    );
  } catch (error) {
    console.error(
      `${dataset.name} flaky tests json:`,
      describeFailure(error),
    );
    return Response.json({
      generatedAt: new Date(clock()).toISOString(),
      error: collectionSub(error),
    }, { status: 503, headers });
  }
}

/** A test as `flaky.json` gives it, of which the other fields are ignored. */
const testSchema = z.object({
  kind: z.string(),
  member: z.string(),
  name: z.string(),
  variant: z.string().nullish(),
}).transform(({ kind, member, name, variant }): TestIdentity => ({
  k: kind,
  s: member,
  n: name,
  ...(variant == null ? {} : { v: variant }),
}));

const withdrawalSchema = z.object({ tests: z.array(testSchema).min(1) });

const markingSchema = withdrawalSchema.extend({
  commit: z.string().regex(/^[0-9a-f]{40}$/, "must be a full commit hash"),
});

/**
 * Marks tests as fixed (`PUT`) or withdraws their marks (`DELETE`). A browser
 * sends another site's page neither method without this server's permission,
 * which it does not give. All of the tests a request names are marked, or
 * none is.
 */
export async function flakyFixesResponse(
  dataset: CiDataset,
  request: Request,
  read: ManifestReader,
  clock: () => number,
  fixes: FlakyFixes,
): Promise<Response> {
  const headers = { "cache-control": "no-store" };
  const refuse = (status: number, error: string, more: object = {}) =>
    Response.json({ error, ...more }, { status, headers });
  if (request.method !== "PUT" && request.method !== "DELETE") {
    return new Response("Method not allowed", {
      status: 405,
      headers: { allow: "PUT, DELETE" },
    });
  }
  let body: unknown;
  try {
    body = await request.json();
  } catch {
    return refuse(400, "Expected a JSON request body.");
  }
  try {
    if (request.method === "DELETE") {
      const parsed = withdrawalSchema.safeParse(body);
      if (!parsed.success) return refuse(400, z.prettifyError(parsed.error));
      await fixes.withdraw(parsed.data.tests);
      return new Response(null, { status: 204 });
    }
    const parsed = markingSchema.safeParse(body);
    if (!parsed.success) return refuse(400, z.prettifyError(parsed.error));
    const { tests, commit } = parsed.data;
    const manifest = await read();
    const held = new Set(
      (manifest === undefined ? [] : flakyTests(manifest)).map((
        { withheld },
      ) => testIdentityKey(withheld.test)),
    );
    const unheld = tests.filter((test) => !held.has(testIdentityKey(test)));
    if (manifest === undefined || unheld.length > 0) {
      return refuse(404, "Only a test held back as flaky can be marked.", {
        tests: unheld.map(namesJson),
      });
    }
    if (!await fixes.isOnMain(commit)) {
      return refuse(409, `The commit is not on \`main\` of ${dataset.repo}.`);
    }
    await fixes.mark(tests, commit, manifest);
    const marked = new Set(tests.map(testIdentityKey));
    const states = new Map(
      [...await fixes.states(manifest)].filter(([key]) => marked.has(key)),
    );
    const { tests: all } = flakyTestsJson(dataset, manifest, clock(), states);
    return Response.json({ tests: all.filter(({ fix }) => fix !== null) }, {
      headers,
    });
  } catch (error) {
    console.error(`${dataset.name} flaky fixes:`, describeFailure(error));
    return refuse(503, "temporarily unavailable");
  }
}
