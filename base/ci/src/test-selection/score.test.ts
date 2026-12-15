import { expect } from "@std/expect";

import {
  churn,
  COST_BUCKETS_PER_DOUBLING,
  COST_RULE,
  costSeconds,
  daysBetween,
  daysHeld,
  emptyContext,
  emptyState,
  flakeCounts,
  flakeRate,
  foldObservations,
  type IdentityState,
  mergeSamples,
  moveHistory,
  type Observation,
  orderDay,
  parseContext,
  percentile90,
  readCostsForward,
  readFailuresForward,
  readNewRealTestFailuresForward,
  renameInContext,
  sampledPercentile90,
  sampleDuration,
  samplesOf,
  scoreInputs,
  sealDay,
  serializeContext,
  trimContext,
  trimWindows,
  value,
} from "./score.ts";
import {
  type CiJob,
  type Disagreement,
  type TestFailure,
  type TestIdentity,
  testIdentityKey,
} from "@commonfabric/test-support/records";
import { describe, it } from "@commonfabric/test-support/test";
import { TEST_DIALS } from "./testing.ts";

const TEST = { k: "unit", s: "memory", n: "space > writes a fact" };
const KEY = testIdentityKey(TEST);

/** One observation, with the parts a case does not care about filled in. */
function saw(
  outcome: "pass" | "fail" | "skip",
  fields: Partial<Observation> = {},
): Observation {
  return {
    test: TEST,
    outcome,
    day: "2026-08-20",
    startedAt: "2026-08-20T00:00:00.000Z",
    commit: "c1",
    source: "main",
    place: "main",
    dirty: false,
    ...fields,
  };
}

/**
 * States for `tests`, as the default branch's earlier records would have
 * left them: only those records add an identity, so a record from
 * anywhere else is folded only into an identity one of these holds.
 */
function holding(
  tests: readonly TestIdentity[] = [TEST],
): Map<string, IdentityState> {
  return new Map(tests.map((test) => [testIdentityKey(test), emptyState()]));
}

/** The state `observations` fold `TEST` into, starting from `holding()`. */
function stateFrom(observations: readonly Observation[]) {
  const state = foldObservations(observations, {
    dials: TEST_DIALS,
    prior: holding(),
  }).get(KEY);
  expect(state).toBeDefined();
  return state!;
}

describe("score", () => {
  describe("a stored fold context", () => {
    it("round-trips what a run learned", () => {
      const context = emptyContext();
      context.mainAtCommit.set("k c1", { day: "2026-08-20", outcome: "fail" });
      context.credited.set("k c1 branch", "2026-08-20");
      context.crowds.set("c1 branch", {
        day: "2026-08-20",
        identities: new Set(["k", "j"]),
      });
      const back = parseContext(serializeContext(context), TEST_DIALS);
      expect(back.mainAtCommit.get("k c1")?.outcome).toBe("fail");
      expect(back.credited.get("k c1 branch")).toBe("2026-08-20");
      expect(back.crowds.get("c1 branch")).toEqual({
        day: "2026-08-20",
        identities: new Set(["k", "j"]),
      });
    });

    it("reads what each run broke as nothing when none was stored", () => {
      const back = parseContext({
        outcomesAtCommit: [],
        mainAtCommit: [],
        credited: [],
        failures: [],
      }, TEST_DIALS);
      expect(back.crowds.size).toBe(0);
    });

    it("drops a run it cannot age, and an identity it cannot name", () => {
      // A run whose day cannot be read is never aged, and would go on
      // counting toward a crowd for good.
      const back = parseContext({
        outcomesAtCommit: [],
        mainAtCommit: [],
        credited: [],
        failures: [],
        crowds: [
          ["c1 a", { day: "nope", identities: ["k"] }],
          ["c1 b", { day: "2026-08-20", identities: ["k", 3] }],
          ["c1 c", { day: "2026-08-20", identities: "k" }],
          ["c1 d", "2026-08-20"],
        ],
      }, TEST_DIALS);
      expect([...back.crowds.keys()]).toEqual(["c1 b"]);
      expect(back.crowds.get("c1 b")?.identities).toEqual(new Set(["k"]));
    });

    it("drops what it cannot read rather than believing it", () => {
      // An unknown outcome would read as one more thing the identity did
      // at that commit, and two of them is the test disagreeing with
      // itself, which suppresses a new real test failure. A credited
      // entry with no readable day can never be aged out, so it
      // suppresses one forever.
      const back = parseContext({
        outcomesAtCommit: [
          ["c1", { day: "2026-08-20", identities: [["k", ["wat"]]] }],
        ],
        mainAtCommit: [["k c1", { day: "nope", outcome: "fail" }]],
        credited: [["k c1 branch", "not a day"]],
        failures: [["k", [{ day: "2026-08-20", source: "branch" }]]],
      }, TEST_DIALS);
      expect(back.outcomesAtCommit.size).toBe(0);
      expect(back.mainAtCommit.size).toBe(0);
      expect(back.credited.size).toBe(0);
      expect(back.failures.size).toBe(1);
    });

    it("rejects a day the calendar does not have", () => {
      // "2026-02-31" parses, rolling forward into March. Believed, it
      // would be aged from three days later than it claims, so a stored
      // entry outlives the window it was meant to be dropped from.
      const back = parseContext({
        outcomesAtCommit: [],
        mainAtCommit: [
          ["k a", { day: "2026-02-31", outcome: "fail" }],
          ["k b", { day: "2026-02-30", outcome: "fail" }],
          ["k c", { day: "2025-02-29", outcome: "fail" }],
          ["k d", { day: "2026-02-28", outcome: "fail" }],
        ],
        credited: [],
        failures: [],
      }, TEST_DIALS);
      expect([...back.mainAtCommit.keys()]).toEqual(["k d"]);
    });

    it("keeps the last day of a month, and a real leap day", () => {
      const back = parseContext({
        outcomesAtCommit: [],
        mainAtCommit: [
          ["k a", { day: "2026-01-31", outcome: "fail" }],
          ["k b", { day: "2024-02-29", outcome: "fail" }],
          ["k c", { day: "2026-12-31", outcome: "fail" }],
        ],
        credited: [],
        failures: [],
      }, TEST_DIALS);
      expect(back.mainAtCommit.size).toBe(3);
    });

    it(
      "starts from nothing rather than believing a shape it cannot read",
      () => {
        // A context is an optimization over re-reading, so an unreadable
        // one costs the two cross-run rules their reach and nothing else.
        for (const value of [undefined, null, 7, "a context", []]) {
          const back = parseContext(value, TEST_DIALS);
          expect(back.outcomesAtCommit.size).toBe(0);
          expect(back.mainAtCommit.size).toBe(0);
          expect(back.credited.size).toBe(0);
          expect(back.failures.size).toBe(0);
        }
      },
    );

    it("keeps only the pairs that are pairs", () => {
      const back = parseContext({
        outcomesAtCommit: "not a list",
        mainAtCommit: [7, ["k a"], [9, { day: "2026-08-20", outcome: "fail" }]],
        credited: [["k a b", "2026-08-20"], [7, "2026-08-20"]],
        failures: 7,
      }, TEST_DIALS);
      expect(back.mainAtCommit.size).toBe(0);
      expect([...back.credited.keys()]).toEqual(["k a b"]);
    });

    it("drops an entry whose held value is not a record", () => {
      const back = parseContext({
        outcomesAtCommit: [["c1", "yesterday"], ["c2", null]],
        mainAtCommit: [["k a", 7], ["k b", null]],
        credited: [],
        failures: [["k a", "not a list"], ["k b", 7]],
      }, TEST_DIALS);
      expect(back.outcomesAtCommit.size).toBe(0);
      expect(back.mainAtCommit.size).toBe(0);
      expect(back.failures.size).toBe(0);
    });

    it("drops an outcome record with no readable day or outcomes", () => {
      const back = parseContext({
        outcomesAtCommit: [
          ["ca", { day: 7, identities: [["k", ["pass"]]] }],
          ["cb", { day: "2026-08-20", identities: "not a list" }],
          ["cc", { day: "2026-08-20", identities: [["k", ["wat"]]] }],
          ["cd", { day: "2026-08-20", identities: [["k", "pass"]] }],
          ["ce", {
            day: "2026-08-20",
            identities: [["k", ["pass", "fail"]]],
          }],
        ],
        mainAtCommit: [
          ["k a", { day: "2026-08-20", outcome: "skip" }],
          ["k b", { day: "2026-08-20", outcome: "pass" }],
        ],
        credited: [],
        failures: [],
      }, TEST_DIALS);
      expect([...back.outcomesAtCommit.keys()]).toEqual(["ce"]);
      // A skip is not an outcome the cross-run rules act on, so a stored
      // one is not a main verdict to be resumed from.
      expect([...back.mainAtCommit.keys()]).toEqual(["k b"]);
    });

    it("keeps a failure list, dropping the failures it cannot read", () => {
      const back = parseContext({
        outcomesAtCommit: [],
        mainAtCommit: [],
        credited: [],
        failures: [["k a", [
          { day: "2026-08-20", source: "branch" },
          { day: "nope", source: "branch" },
          { day: "2026-08-20", source: 7 },
          null,
        ]]],
      }, TEST_DIALS);
      expect(back.failures.get("k a")?.length).toBe(1);
    });

    it("stores one run for each job, however many copies of it its observations carry", () => {
      // A batch replayed from disk gives each observation its own copy of
      // its job, equal to every other observation's of the same job.
      const second = { ...TEST, n: "space > reads a fact" };
      const storedRuns = (first: CiJob, other: CiJob) => {
        const context = emptyContext();
        foldObservations([
          saw("pass", { test: TEST, ci: { ...first } }),
          saw("pass", { test: second, ci: { ...other } }),
        ], { dials: TEST_DIALS, prior: holding([TEST, second]), context });
        return serializeContext(context).outcomesAtCommit.map(([, seen]) =>
          seen.runs
        );
      };
      const job = { runId: "7", runAttempt: 1, job: "Test (1/8)" };
      const retried = { ...job, runAttempt: 2 };
      const sibling = { ...job, job: "Test (2/8)" };
      expect(storedRuns(job, job)).toEqual([[{ place: "main", ci: job }]]);
      for (const other of [retried, sibling]) {
        expect(storedRuns(job, other)).toEqual([[
          { place: "main", ci: job },
          { place: "main", ci: other },
        ]]);
      }
    });

    it("stores one run for a job its outcomes at one commit name across batches", () => {
      const second = { ...TEST, n: "space > reads a fact" };
      const ci = { runId: "7", runAttempt: 1, job: "Test (1/8)" };
      const prior = holding([TEST, second]);
      const context = emptyContext();
      foldObservations([saw("pass", { test: TEST, ci: { ...ci } })], {
        dials: TEST_DIALS,
        prior,
        context,
      });
      const carried = parseContext(serializeContext(context), TEST_DIALS);
      foldObservations([saw("pass", { test: second, ci: { ...ci } })], {
        dials: TEST_DIALS,
        prior,
        context: carried,
      });
      const stored = serializeContext(carried);
      expect(stored.outcomesAtCommit.map(([, seen]) => seen.runs)).toEqual([[
        { place: "main", ci },
      ]]);
    });

    it("keeps a failure the default branch explained as explained", () => {
      const context = emptyContext();
      context.failures.set("k", [
        { day: "2026-08-20", source: "a", brokenOnMain: true },
        { day: "2026-08-20", source: "b" },
      ]);
      const back = parseContext(serializeContext(context), TEST_DIALS);
      expect(back.failures.get("k")).toEqual([
        { day: "2026-08-20", source: "a", brokenOnMain: true },
        { day: "2026-08-20", source: "b" },
      ]);
    });

    it("reads a mark it does not recognize as no mark", () => {
      // A failure read as explained when it was not would take a source
      // away from the environmental rule, so only `true` is believed.
      const back = parseContext({
        outcomesAtCommit: [],
        mainAtCommit: [],
        credited: [],
        failures: [["k", [
          { day: "2026-08-20", source: "a", brokenOnMain: "yes" },
        ]]],
      }, TEST_DIALS);
      expect(back.failures.get("k")).toEqual([
        { day: "2026-08-20", source: "a" },
      ]);
    });

    it("drops a whole entry when nothing in it survives", () => {
      const back = parseContext({
        outcomesAtCommit: [],
        mainAtCommit: [],
        credited: [],
        failures: [["k a", [{ day: "nope", source: "branch" }]]],
      }, TEST_DIALS);
      expect(back.failures.size).toBe(0);
    });

    it("ages out what the rules can no longer reach", () => {
      const context = emptyContext();
      context.mainAtCommit.set("k old", { day: "2026-01-01", outcome: "fail" });
      context.mainAtCommit.set("k new", { day: "2026-08-20", outcome: "fail" });
      context.credited.set("k old branch", "2026-01-01");
      context.crowds.set("c0 branch", {
        day: "2026-01-01",
        identities: new Set(["k"]),
      });
      context.crowds.set("c1 branch", {
        day: "2026-08-20",
        identities: new Set(["k"]),
      });
      trimContext(context, "2026-08-20", TEST_DIALS);
      expect([...context.mainAtCommit.keys()]).toEqual(["k new"]);
      expect(context.credited.size).toBe(0);
      expect([...context.crowds.keys()]).toEqual(["c1 branch"]);
    });

    it("drops a failure list once every failure in it is stale", () => {
      const context = emptyContext();
      context.failures.set("k gone", [{ day: "2020-01-01", source: "a" }]);
      context.failures.set("k here", [
        { day: "2020-01-01", source: "a" },
        { day: "2026-08-20", source: "b" },
      ]);
      context.outcomesAtCommit.set("old", {
        day: "2020-01-01",
        identities: new Map([["k", new Map([["fail", undefined]])]]),
      });
      trimContext(context, "2026-08-20", TEST_DIALS);
      expect([...context.failures.keys()]).toEqual(["k here"]);
      expect(context.failures.get("k here")?.length).toBe(1);
      expect(context.outcomesAtCommit.size).toBe(0);
    });
  });

  describe("the batch it is handed", () => {
    it("refuses an iterator, which replays nothing after the first pass", () => {
      function* once(): Generator<Observation> {
        yield saw("fail", { commit: "c1" });
      }
      expect(() => foldObservations(once(), { dials: TEST_DIALS })).toThrow(
        "needs an iterable that replays",
      );
    });

    it("takes an iterable that hands out a fresh iterator each time", () => {
      const batch = [saw("fail", { commit: "c1" })];
      expect(foldObservations({
        *[Symbol.iterator]() {
          yield* batch;
        },
      }, { dials: TEST_DIALS }))
        .toEqual(foldObservations(batch, { dials: TEST_DIALS }));
    });
  });

  describe("what counts as a new real test failure", () => {
    it("counts a failure on a branch where main was green", () => {
      const state = stateFrom([
        saw("pass", { day: "2026-08-19", commit: "c0" }),
        saw("fail", { commit: "c1", place: "pr", source: "fix-writes" }),
      ]);
      expect(state.prCatches).toBe(1);
      expect(state.lastCatch).toBe("2026-08-20");
    });

    it("counts nothing at a commit where main was already red", () => {
      const state = stateFrom([
        saw("fail", { day: "2026-08-19", commit: "c0" }),
        saw("fail", { commit: "c1", place: "pr", source: "fix-writes" }),
      ]);
      expect(state.prCatches).toBe(0);
    });

    it("counts a failure on a branch after main went green again", () => {
      const state = stateFrom([
        saw("fail", { day: "2026-08-18", commit: "c0" }),
        saw("pass", { day: "2026-08-19", commit: "c1" }),
        saw("fail", { commit: "c2", place: "pr", source: "fix-writes" }),
      ]);
      expect(state.prCatches).toBe(1);
    });

    it("counts a failure apart only where it was on main", () => {
      // A failure on a branch may be the change being worked on breaking
      // the test; one on the default branch is the test failing where
      // every test runs.
      const state = stateFrom([
        saw("fail", { day: "2026-08-19", commit: "c0" }),
        saw("fail", { commit: "c2", place: "pr", source: "fix-writes" }),
      ]);
      expect(state.failuresByDay).toEqual({ "2026-08-19": 1, "2026-08-20": 1 });
      expect(state.mainFailuresByDay).toEqual({ "2026-08-19": 1 });
    });

    it("counts a breakage on main on every day it goes on failing", () => {
      const state = stateFrom([
        saw("fail", { day: "2026-08-18", commit: "c1" }),
        saw("fail", { day: "2026-08-19", commit: "c2" }),
        saw("fail", { commit: "c3" }),
      ]);
      expect(state.mainFailuresByDay).toEqual({
        "2026-08-18": 1,
        "2026-08-19": 1,
        "2026-08-20": 1,
      });
    });

    it("counts a disagreement on main as failing there, whichever batch its rerun is in", () => {
      // The count is of failures, whatever the fold later makes of them,
      // so where the passing rerun is folded does not change it.
      const together = stateFrom([saw("pass"), saw("fail")]);
      const failed = foldObservations([saw("fail")], {
        dials: TEST_DIALS,
        prior: holding(),
      });
      const apart = foldObservations([saw("pass")], {
        dials: TEST_DIALS,
        prior: failed,
      }).get(
        KEY,
      )!;
      for (const state of [together, apart]) {
        expect(state.flakesByDay).toEqual({ "2026-08-20": 1 });
        expect(state.mainFailuresByDay).toEqual({ "2026-08-20": 1 });
      }
    });

    it("reads a pass and a failure on one workstation with no uncommitted changes as a flake", () => {
      const local = { place: "local" as const, source: "ianh" };
      const state = stateFrom([saw("fail", local), saw("pass", local)]);
      expect(state.localCatches).toBe(0);
      expect(state.flakesByDay).toEqual({ "2026-08-20": 1 });
    });

    it("reads a failure ended by uncommitted changes as a new real test failure", () => {
      // Someone's test fails, they edit the code until it passes, and only
      // then commit. Nothing but the edits came between the two.
      const local = { place: "local" as const, source: "ianh" };
      const edited = { ...local, dirty: true };
      for (
        const runs of [
          [saw("fail", local), saw("fail", edited), saw("pass", edited)],
          [saw("pass", local), saw("fail", edited), saw("pass", edited)],
        ]
      ) {
        const state = stateFrom(runs);
        expect(state.flakesByDay).toEqual({});
        expect(state.disagreements).toBeUndefined();
        expect(state.localCatches).toBe(1);
      }
    });

    it("reads no failure with uncommitted changes as a flake, in any batch", () => {
      const context = emptyContext();
      const prior = holding();
      foldObservations([saw("pass")], { dials: TEST_DIALS, prior, context });
      foldObservations([
        saw("fail", { place: "local", source: "ianh", dirty: true }),
      ], { dials: TEST_DIALS, prior, context });
      foldObservations([saw("pass")], { dials: TEST_DIALS, prior, context });
      const state = prior.get(KEY)!;
      expect(state.flakesByDay).toEqual({});
      expect(state.failuresByDay).toEqual({ "2026-08-20": 1 });
      expect(state.localCatches).toBe(1);
    });

    it("still reads a disagreement beside a run with uncommitted changes as a flake", () => {
      const state = stateFrom([
        saw("fail", { place: "pr", source: "branch" }),
        saw("fail", { place: "local", source: "ianh", dirty: true }),
        saw("pass", { place: "pr", source: "branch" }),
      ]);
      expect(state.flakesByDay).toEqual({ "2026-08-20": 1 });
      expect(state.prCatches).toBe(0);
      expect(state.localCatches).toBe(1);
    });

    it("reads no pass with uncommitted changes as ending a failure on main", () => {
      const edited = saw("pass", {
        place: "local",
        source: "ianh",
        dirty: true,
      });
      const fixed = saw("pass", { commit: "c2" });
      for (
        const batches of [[[saw("fail"), edited, fixed]], [[saw("fail")], [
          edited,
        ], [fixed]]]
      ) {
        const context = emptyContext();
        const prior = holding();
        for (const batch of batches) {
          foldObservations(batch, { dials: TEST_DIALS, prior, context });
        }
        expect(prior.get(KEY)!.flakesByDay).toEqual({});
        expect(prior.get(KEY)!.mainCatches).toBe(1);
      }
    });

    it("reads no pass with uncommitted changes as contradicting a later failure", () => {
      const prior = holding();
      const context = emptyContext();
      foldObservations([
        saw("pass", { place: "local", source: "ianh", dirty: true }),
      ], { dials: TEST_DIALS, prior, context });
      foldObservations([
        saw("fail", { place: "pr", source: "branch" }),
      ], {
        dials: TEST_DIALS,
        prior,
        context: parseContext(serializeContext(context), TEST_DIALS),
      });
      expect(prior.get(KEY)!.flakesByDay).toEqual({});
      expect(prior.get(KEY)!.prCatches).toBe(1);
    });

    it("reads a pass and a failure at one commit as a flake", () => {
      const state = stateFrom([
        saw("pass", { commit: "c1", place: "pr", source: "branch" }),
        saw("fail", { commit: "c1", place: "pr", source: "branch" }),
      ]);
      expect(state.prCatches).toBe(0);
      expect(state.flakesByDay["2026-08-20"]).toBe(1);
      // Two runs, one of them a disagreement. Nothing is charged
      // against that, so it reads as the half it is and the test is too
      // noisy to judge a change by until it has run enough to say
      // otherwise.
      expect(flakeRate(state, "2026-08-20", TEST_DIALS)).toBe(0.5);
      expect(flakeRate(state, "2026-08-20", TEST_DIALS)).toBeGreaterThan(
        TEST_DIALS.FLAKE_EXCLUSION_RATE,
      );
    });

    it("reads a failure across many branches as the environment", () => {
      const branches = ["a", "b", "c", "d", "e", "f"];
      const state = stateFrom(
        branches.map((branch, i) =>
          saw("fail", { commit: `c${i}`, place: "pr", source: branch })
        ),
      );
      expect(state.prCatches).toBe(0);
    });

    it("counts one new real test failure however often a broken commit is re-run", () => {
      const state = stateFrom([
        saw("fail", { commit: "c1", place: "pr", source: "branch" }),
        saw("fail", { commit: "c1", place: "pr", source: "branch" }),
        saw("fail", { commit: "c1", place: "pr", source: "branch" }),
      ]);
      expect(state.prCatches).toBe(1);
    });

    it("weighs a new real test failure on a workstation by a workstation's weight", () => {
      const state = stateFrom([
        saw("fail", { commit: "c1", place: "local", source: "ianh" }),
      ]);
      expect(state.localCatches).toBe(1);
      expect(scoreInputs(state, "2026-08-20", TEST_DIALS).catches).toBe(
        TEST_DIALS.NEW_REAL_TEST_FAILURE_WEIGHT_LOCAL,
      );
    });
  });

  describe("a failure on main, judged by what came next", () => {
    it("waits while the same failure is still there", () => {
      const state = stateFrom([
        saw("fail", { day: "2026-08-19", commit: "c0" }),
        saw("fail", { commit: "c1" }),
      ]);
      expect(state.mainCatches).toBe(0);
      expect(state.pendingMain.length).toBe(2);
    });

    it("counts a new real test failure once a later run passes", () => {
      const state = stateFrom([
        saw("fail", { day: "2026-08-19", commit: "c0" }),
        saw("pass", { commit: "c1" }),
      ]);
      expect(state.mainCatches).toBe(1);
      expect(state.pendingMain).toEqual([]);
    });

    it("counts one new real test failure for a run of failures one change ended", () => {
      // A test red across several commits on the default branch has one
      // thing wrong with it, and the change that makes it green fixed
      // that one thing.
      const state = stateFrom([
        saw("fail", { day: "2026-08-17", commit: "c0" }),
        saw("fail", { day: "2026-08-18", commit: "c1" }),
        saw("fail", { day: "2026-08-19", commit: "c2" }),
        saw("pass", { commit: "c3" }),
      ]);
      expect(state.mainCatches).toBe(1);
      expect(state.lastCatch).toBe("2026-08-17");
      expect(state.pendingMain).toEqual([]);
      // One new real test failure and nothing else: the run resolved, so
      // none of the failures in it is also flake evidence.
      expect(flakeRate(state, "2026-08-20", TEST_DIALS)).toBe(0);
    });

    it("reads a green rerun of the same commit as a flake", () => {
      // The two runs can arrive in separate batches, so the same-commit
      // check inside one batch does not see this pair.
      const state = stateFrom([
        saw("fail", { commit: "c1" }),
        saw("pass", {
          commit: "c1",
          day: "2026-08-21",
          startedAt: "2026-08-21T00:00:00.000Z",
        }),
      ]);
      expect(state.mainCatches).toBe(0);
      expect(state.flakesByDay["2026-08-20"]).toBe(1);
      expect(flakeRate(state, "2026-08-21", TEST_DIALS)).toBeGreaterThan(
        TEST_DIALS.FLAKE_EXCLUSION_RATE,
      );
    });
    it("reads a full run's rerun of its own failure as a flake", () => {
      // A lane of the full run that saw a test fail runs it again, and
      // ships the rerun in the run's own records: the same commit, the
      // same start, the same seed. Commits that alternate between failing
      // and passing are otherwise a run of new real test failures.
      const history = (rerun: boolean) =>
        ["c1", "c2", "c3", "c4"].flatMap((commit, at) => {
          const run = {
            commit,
            seed: 7,
            startedAt: `2026-08-20T0${at}:00:00.000Z`,
          };
          return at % 2 === 1
            ? [saw("pass", run)]
            : [saw("fail", run), ...rerun ? [saw("pass", run)] : []];
        });
      expect(stateFrom(history(false)).mainCatches).toBe(2);
      const state = stateFrom(history(true));
      expect(state.mainCatches).toBe(0);
      expect(state.pendingMain).toEqual([]);
      expect(state.flakesByDay["2026-08-20"]).toBe(2);
      expect(flakeRate(state, "2026-08-20", TEST_DIALS)).toBeGreaterThan(
        TEST_DIALS.FLAKE_EXCLUSION_RATE,
      );
    });
  });

  describe("a rerun of a commit inside a stretch of failures", () => {
    it("reads a green rerun in the same batch as a flake too", () => {
      const state = stateFrom([
        saw("fail", { commit: "c0", day: "2026-08-19" }),
        saw("fail", { commit: "c1" }),
        saw("pass", {
          commit: "c1",
          day: "2026-08-21",
          startedAt: "2026-08-21T00:00:00.000Z",
        }),
      ]);
      expect(state.mainCatches).toBe(0);
      expect(state.flakesByDay).toEqual({ "2026-08-20": 1 });
      expect(state.pendingMain).toEqual([]);
    });

    it("reads a green rerun of a later failing commit as a flake", () => {
      // The rerun passed where the commit failed before, so the stretch
      // ends in the test disagreeing with itself rather than in a fix.
      const prior = new Map<string, IdentityState>();
      const context = emptyContext();
      foldObservations([
        saw("fail", { commit: "c0", day: "2026-08-19" }),
        saw("fail", { commit: "c1" }),
      ], { dials: TEST_DIALS, prior, context });
      foldObservations([
        saw("pass", {
          commit: "c1",
          day: "2026-08-21",
          startedAt: "2026-08-21T00:00:00.000Z",
        }),
      ], { dials: TEST_DIALS, prior, context });
      const state = prior.get(KEY)!;
      expect(state.mainCatches).toBe(0);
      expect(state.flakesByDay).toEqual({ "2026-08-20": 1 });
      expect(state.pendingMain).toEqual([]);
    });
  });

  describe("the order a run's tests were shuffled into", () => {
    it("reads a pass and a failure at one commit in two orders as no flake", () => {
      // An order-dependent test passes in one order and fails in another.
      // That is a bug in the test, not chance, and a flake rate high
      // enough would withhold it from pull requests rather than get it
      // fixed.
      const state = stateFrom([
        saw("pass", { seed: 20260921, place: "pr", source: "branch" }),
        saw("fail", { seed: 20260922, place: "pr", source: "branch" }),
      ]);
      expect(state.flakesByDay["2026-08-20"] ?? 0).toBe(0);
      expect(flakeRate(state, "2026-08-20", TEST_DIALS)).toBe(0);
    });

    it("still reads a pass and a failure in one order as a flake", () => {
      const state = stateFrom([
        saw("pass", { seed: 20260922, place: "pr", source: "branch" }),
        saw("fail", { seed: 20260922, place: "pr", source: "branch" }),
      ]);
      expect(state.flakesByDay["2026-08-20"]).toBe(1);
    });

    it("keeps a seeded run apart from one in declaration order", () => {
      // A run with no seed ran its tests in the order they were declared,
      // which is an order of its own.
      const state = stateFrom([
        saw("pass", { place: "pr", source: "branch" }),
        saw("fail", { seed: 20260922, place: "pr", source: "branch" }),
      ]);
      expect(state.flakesByDay["2026-08-20"] ?? 0).toBe(0);
    });

    it("credits no new real test failure to a failure on main that a new order ended", () => {
      // The order moved on and the test stopped failing, which says
      // nothing about whether any change fixed it, so the failure goes on
      // waiting for a run in its own order.
      const state = stateFrom([
        saw("fail", { day: "2026-08-19", commit: "c0", seed: 20260819 }),
        saw("pass", { commit: "c1", seed: 20260820 }),
      ]);
      expect(state.mainCatches).toBe(0);
      expect(state.pendingMain.map((pending) => pending.seed)).toEqual([
        20260819,
      ]);
      expect(flakeRate(state, "2026-08-20", TEST_DIALS)).toBe(0);
    });

    it("judges a failure in the pass's order beside one in another", () => {
      // The failure in another order does not take the same-order failure
      // after it down with it, and the stretch the pass ends takes it too.
      const state = stateFrom([
        saw("fail", { day: "2026-08-19", commit: "c0", seed: 20260819 }),
        saw("fail", { day: "2026-08-20", commit: "c1", seed: 20260820 }),
        saw("pass", { commit: "c2", seed: 20260820 }),
      ]);
      expect(state.mainCatches).toBe(1);
      expect(state.lastCatch).toBe("2026-08-20");
      expect(state.pendingMain).toEqual([]);
    });

    it("credits one new real test failure to a breakage failing in two orders", () => {
      // The run under the next day's seed saw the breakage the day's push
      // did. The fix that ends it in the day's order ends it in both, so
      // the next day's first push, passing in the other order, credits
      // nothing more.
      const state = stateFrom([
        saw("fail", { commit: "c1", seed: 20260820 }),
        saw("fail", {
          commit: "c1",
          seed: 20260821,
          startedAt: "2026-08-20T11:00:00.000Z",
        }),
        saw("pass", {
          commit: "c2",
          seed: 20260820,
          startedAt: "2026-08-20T12:00:00.000Z",
        }),
        saw("pass", {
          commit: "c3",
          seed: 20260821,
          day: "2026-08-21",
          startedAt: "2026-08-21T08:00:00.000Z",
        }),
      ]);
      expect(state.mainCatches).toBe(1);
      expect(state.lastCatch).toBe("2026-08-20");
      expect(state.pendingMain).toEqual([]);
    });

    it("reads main as failing in its own order after a pass in another", () => {
      // An order-dependent test can fail in the day's order and pass in
      // the next day's. A pull request failing it in the day's order
      // learned nothing `main` did not already show.
      const state = stateFrom([
        saw("fail", { commit: "c1", seed: 20260820 }),
        saw("pass", {
          commit: "c1",
          seed: 20260821,
          startedAt: "2026-08-20T11:00:00.000Z",
        }),
        saw("fail", {
          commit: "c2",
          seed: 20260820,
          place: "pr",
          source: "branch",
          startedAt: "2026-08-20T12:00:00.000Z",
        }),
      ]);
      expect(state.prCatches).toBe(0);
    });

    it("leaves a pull request's new real test failure alone after a failure in another order", () => {
      const state = stateFrom([
        saw("pass", { commit: "c1", seed: 20260820 }),
        saw("fail", {
          commit: "c1",
          seed: 20260821,
          startedAt: "2026-08-20T11:00:00.000Z",
        }),
        saw("fail", {
          commit: "c2",
          seed: 20260820,
          place: "pr",
          source: "branch",
          startedAt: "2026-08-20T12:00:00.000Z",
        }),
      ]);
      expect(state.prCatches).toBe(1);
    });

    it("leaves other orders waiting when a pass finds only aged failures", () => {
      // The pass's own order holds only a failure older than any window
      // a state keeps, so it judges nothing, and the failure in the other
      // order is still there for a pass in its own.
      const state = stateFrom([
        saw("fail", {
          commit: "c0",
          seed: 20260101,
          day: "2026-01-01",
          startedAt: "2026-01-01T00:00:00.000Z",
        }),
        saw("fail", { commit: "c1", seed: 20260821 }),
        saw("pass", {
          commit: "c2",
          seed: 20260101,
          startedAt: "2026-08-20T11:00:00.000Z",
        }),
        saw("pass", {
          commit: "c3",
          seed: 20260821,
          startedAt: "2026-08-20T12:00:00.000Z",
        }),
      ]);
      expect(state.mainCatches).toBe(1);
      expect(state.lastCatch).toBe("2026-08-20");
      expect(state.pendingMain).toEqual([]);
    });

    it("judges a failure in its own order after a pass in another", () => {
      // The run of `main` under the next day's seed lands between the
      // day's pushes. Its pass leaves the day's failures waiting, so a
      // rerun of the failing push still reads as the flake it is, and a
      // later push in that order still credits a new real test failure.
      const prior = new Map<string, IdentityState>();
      const context = emptyContext();
      const fold = (observation: Observation) =>
        foldObservations([observation], {
          dials: TEST_DIALS,
          prior,
          context,
        });
      fold(saw("fail", { commit: "c1", seed: 20260820 }));
      fold(saw("pass", {
        commit: "c1",
        seed: 20260821,
        startedAt: "2026-08-20T11:00:00.000Z",
      }));
      fold(saw("pass", {
        commit: "c1",
        seed: 20260820,
        startedAt: "2026-08-20T12:00:00.000Z",
      }));
      const rerun = prior.get(KEY)!;
      expect(rerun.flakesByDay["2026-08-20"]).toBe(1);
      expect(rerun.mainCatches).toBe(0);
      expect(rerun.pendingMain).toEqual([]);

      const later = stateFrom([
        saw("fail", { commit: "c1", seed: 20260820 }),
        saw("pass", {
          commit: "c1",
          seed: 20260821,
          startedAt: "2026-08-20T11:00:00.000Z",
        }),
        saw("pass", {
          commit: "c2",
          seed: 20260820,
          startedAt: "2026-08-20T12:00:00.000Z",
        }),
      ]);
      expect(later.mainCatches).toBe(1);
      expect(later.pendingMain).toEqual([]);
    });

    it("still credits a new real test failure to a failure a later commit in one order ended", () => {
      const state = stateFrom([
        saw("fail", { day: "2026-08-20", commit: "c0", seed: 20260820 }),
        saw("pass", { commit: "c1", seed: 20260820 }),
      ]);
      expect(state.mainCatches).toBe(1);
    });

    it("reads a rerun of one commit in another order as neither flake nor new real test failure", () => {
      const state = stateFrom([
        saw("fail", { commit: "c1", seed: 20260820 }),
        saw("pass", {
          commit: "c1",
          seed: 20260821,
          day: "2026-08-21",
          startedAt: "2026-08-21T00:00:00.000Z",
        }),
      ]);
      expect(state.mainCatches).toBe(0);
      expect(state.flakesByDay["2026-08-20"] ?? 0).toBe(0);
    });
  });

  describe("variants", () => {
    it("scores a variant apart from the default it shadows", () => {
      const marked = { ...TEST, v: "server-execution" };
      const folded = foldObservations([
        saw("fail", { commit: "c1", place: "pr", source: "branch" }),
        saw("pass", {
          test: marked,
          commit: "c1",
          place: "pr",
          source: "branch",
        }),
      ], { dials: TEST_DIALS, prior: holding([TEST, marked]) });
      const markedKey = JSON.stringify([
        marked.k,
        marked.s,
        marked.n,
        marked.v,
      ]);
      expect(folded.get(KEY)!.prCatches).toBe(1);
      expect(folded.get(markedKey)!.prCatches).toBe(0);
    });
  });

  describe("which records add an identity", () => {
    for (const place of ["pr", "local"] as const) {
      it(`adds none for a record from ${place}`, () => {
        const failed = saw("fail", { place, source: "branch" });
        expect(foldObservations([failed], { dials: TEST_DIALS }).has(KEY))
          .toBe(false);
        expect(stateFrom([failed]).failuresByDay["2026-08-20"]).toBe(1);
      });
    }

    it("adds one for a record from the default branch", () => {
      const folded = foldObservations([saw("pass")], { dials: TEST_DIALS });
      expect(folded.get(KEY)?.runsByDay).toEqual({ "2026-08-20": 1 });
    });

    /** A failure on a branch of its own, at a commit of its own. */
    function branchFailure(source: string, hour: number): Observation {
      return saw("fail", {
        place: "pr",
        source,
        commit: `c-${source}`,
        startedAt: `2026-08-20T${String(hour).padStart(2, "0")}:00:00.000Z`,
      });
    }

    it("reads no failure from before the default branch recorded the test as the environment", () => {
      // Four branches failing the test before it lands would make a fifth
      // failure after it lands the environment's, were they counted.
      const folded = foldObservations([
        ...["a", "b", "c", "d"].map((source, at) => branchFailure(source, at)),
        saw("pass", { startedAt: "2026-08-20T05:00:00.000Z" }),
        branchFailure("e", 6),
      ], { dials: TEST_DIALS });
      expect(folded.get(KEY)?.prCatches).toBe(1);
      // The same four after it landed are the environment.
      const landed = foldObservations([
        saw("pass"),
        ...["a", "b", "c", "d"].map((source, at) =>
          branchFailure(source, at + 1)
        ),
        branchFailure("e", 6),
      ], { dials: TEST_DIALS });
      expect(landed.get(KEY)?.prCatches).toBe(0);
    });

    it("reads no pass from before the default branch recorded the test as a flake", () => {
      // A branch passing and then failing at one commit disagreed with
      // itself, but its pass came before the test was recorded.
      const at = (hour: number) => `2026-08-20T0${hour}:00:00.000Z`;
      const branch = { place: "pr" as const, source: "branch", commit: "c9" };
      const folded = foldObservations([
        saw("pass", { ...branch, startedAt: at(0) }),
        saw("pass", { startedAt: at(1) }),
        saw("fail", { ...branch, startedAt: at(2) }),
      ], { dials: TEST_DIALS });
      expect(folded.get(KEY)?.flakesByDay).toEqual({});
      expect(folded.get(KEY)?.prCatches).toBe(1);
      const landed = foldObservations([
        saw("pass", { startedAt: at(0) }),
        saw("pass", { ...branch, startedAt: at(1) }),
        saw("fail", { ...branch, startedAt: at(2) }),
      ], { dials: TEST_DIALS });
      expect(landed.get(KEY)?.flakesByDay).toEqual({ "2026-08-20": 1 });
    });

    it("keeps no older commit's outcomes for a failure from before the test was recorded", () => {
      // A commit that slides out of reach keeps the outcomes of a test
      // that has failed, so a rerun there in a later batch can still
      // disagree with them. The branch's failure before the default branch
      // recorded the test is not one of its failures, so the pass at `p` is
      // let go, and the rerun failing there is a failure, not a flake.
      const at = (minute: number) =>
        `2026-08-20T10:${String(minute).padStart(2, "0")}:00.000Z`;
      const branch = { place: "pr" as const, source: "branch" };
      const flakesAfter = (first: readonly Observation[]) => {
        const context = emptyContext();
        const prior = foldObservations([
          ...first,
          saw("pass", { ...branch, commit: "p", startedAt: at(2) }),
          ...Array.from(
            { length: TEST_DIALS.FLAKE_COMMIT_REACH + 1 },
            (_, index) =>
              saw("pass", { commit: `m${index}`, startedAt: at(index + 3) }),
          ),
        ], { dials: TEST_DIALS, context });
        return foldObservations([
          saw("fail", { ...branch, commit: "p", startedAt: at(50) }),
        ], { dials: TEST_DIALS, context, prior }).get(KEY)?.flakesByDay;
      };
      expect(flakesAfter([
        saw("fail", { ...branch, commit: "c0", startedAt: at(0) }),
        saw("pass", { commit: "m", startedAt: at(1) }),
      ])).toEqual({});
      // Recorded first, the same failure is one of the test's, and the
      // pass is kept.
      expect(flakesAfter([
        saw("pass", { commit: "m", startedAt: at(0) }),
        saw("fail", { ...branch, commit: "c0", startedAt: at(1) }),
      ])).toEqual({ "2026-08-20": 1 });
    });

    it("folds a record from elsewhere once the default branch has recorded the test", () => {
      // In time order: the branch's run before the default branch's first
      // record of the test adds nothing, and its run after it is folded.
      const branch = { place: "pr" as const, source: "branch" };
      const folded = foldObservations([
        saw("fail", {
          ...branch,
          day: "2026-08-19",
          startedAt: "2026-08-19T00:00:00.000Z",
        }),
        saw("pass"),
        saw("fail", {
          ...branch,
          day: "2026-08-21",
          startedAt: "2026-08-21T00:00:00.000Z",
        }),
      ], { dials: TEST_DIALS });
      expect(folded.get(KEY)?.runsByDay).toEqual({
        "2026-08-20": 1,
        "2026-08-21": 1,
      });
    });
  });

  describe("the value formula", () => {
    it("scores a test that never failed anywhere at exactly the floor", () => {
      const state = stateFrom([saw("pass")]);
      expect(
        value(
          scoreInputs(state, "2026-08-20", TEST_DIALS),
          "2026-08-20",
          TEST_DIALS,
        ),
      ).toBe(
        TEST_DIALS.VALUE_FLOOR,
      );
    });

    it("scores failures that were not new real test failures at the floor plus churn", () => {
      // Every failure here disagrees with a pass at the same commit, so
      // none is a new real test failure, and what is left is the churn
      // term alone.
      const state = stateFrom([
        saw("pass", { commit: "c1", place: "pr", source: "branch" }),
        saw("fail", { commit: "c1", place: "pr", source: "branch" }),
      ]);
      const inputs = scoreInputs(state, "2026-08-20", TEST_DIALS);
      expect(inputs.catches).toBe(0);
      expect(inputs.lastCatch).toBeUndefined();
      const scored = value(inputs, "2026-08-20", TEST_DIALS);
      expect(Number.isFinite(scored)).toBe(true);
      expect(scored).toBeGreaterThan(TEST_DIALS.VALUE_FLOOR);
      expect(scored).toBeCloseTo(
        TEST_DIALS.VALUE_FLOOR + TEST_DIALS.WEIGHT_CHURN * inputs.churn,
        10,
      );
    });

    it("keeps an old proven test ahead of one with no record", () => {
      const proven = {
        catches: 4,
        lastCatch: "2024-08-20",
        sources: 2,
        churn: 0,
      };
      const unproven = {
        catches: 0,
        sources: 0,
        churn: 0,
      };
      expect(value(proven, "2026-08-20", TEST_DIALS)).toBeGreaterThan(
        value(unproven, "2026-08-20", TEST_DIALS),
      );
    });

    it("saturates, so a fifth new real test failure cannot crowd everything out", () => {
      const at = (catches: number) =>
        value(
          {
            catches,
            lastCatch: "2026-08-20",
            sources: 1,
            churn: 0,
          },
          "2026-08-20",
          TEST_DIALS,
        );
      expect(at(3) - at(2)).toBeLessThan(at(2) - at(1));
      expect(at(5) - at(4)).toBeLessThan(at(3) - at(2));
      expect(at(100)).toBeLessThan(1);
    });

    it("decays a new real test failure slowly and never below the freshness floor", () => {
      const at = (lastCatch: string) =>
        value(
          { catches: 4, lastCatch, sources: 0, churn: 0 },
          "2026-08-20",
          TEST_DIALS,
        );
      expect(at("2026-08-13")).toBeGreaterThan(at("2026-04-20"));
      expect(at("2024-08-20")).toBeGreaterThan(TEST_DIALS.VALUE_FLOOR);
    });
  });

  describe("churn", () => {
    it("puts a live failure ahead of a long-dead outage", () => {
      const live = emptyState();
      for (let age = 0; age < 3; age++) {
        const day = dayBefore("2026-08-20", age);
        live.runsByDay[day] = 250;
        live.failuresByDay[day] = 250;
      }
      const healed = emptyState();
      for (let age = 240; age < 247; age++) {
        const day = dayBefore("2026-08-20", age);
        healed.runsByDay[day] = 250;
        healed.failuresByDay[day] = 150;
      }
      for (let age = 0; age < 240; age++) {
        healed.runsByDay[dayBefore("2026-08-20", age)] = 250;
      }
      expect(churn(live, "2026-08-20", TEST_DIALS)).toBeGreaterThan(
        churn(healed, "2026-08-20", TEST_DIALS),
      );
    });

    it("is zero for a test that has never run", () => {
      expect(churn(emptyState(), "2026-08-20", TEST_DIALS)).toBe(0);
    });
  });

  describe("cost", () => {
    it("combines a day read across two runs without double counting", () => {
      // A day arrives over as many runs as it takes, so sealing combines
      // rather than replaces — and nothing else writes a day's sample, or
      // the combination would fold a running value into itself.
      const state = emptyState();
      sealDay(state, "2026-08-20", samplesOf([100, 100, 900]));
      sealDay(state, "2026-08-20", samplesOf([200]));
      expect(state.costByDay["2026-08-20"]).toEqual({
        ...samplesOf([100, 100, 200, 900]),
        rule: COST_RULE,
      });
    });

    it("reads a day the same whatever runs it arrived over", () => {
      // The day is one population; which run carried which part of it is
      // an accident of when objects reached the store.
      const whole = Array.from({ length: 40 }, (_, i) => (i + 1) * 10);
      const once = emptyState();
      sealDay(once, "2026-08-20", samplesOf(whole));
      const split = emptyState();
      const cuts = [0, 7, 9, 31, whole.length];
      for (let part = 1; part < cuts.length; part++) {
        sealDay(
          split,
          "2026-08-20",
          samplesOf(whole.slice(cuts[part - 1], cuts[part])),
        );
      }
      expect(costSeconds(split, "2026-08-20", TEST_DIALS))
        .toBe(costSeconds(once, "2026-08-20", TEST_DIALS));
    });

    it("does not let one execution sealed alone stand for its day", () => {
      // The batch a slow execution arrives in can hold nothing else, and
      // a percentile of that batch would be that execution.
      const state = emptyState();
      sealDay(state, "2026-08-20", samplesOf(Array(45).fill(64)));
      sealDay(state, "2026-08-20", samplesOf([300_000]));
      expect(costSeconds(state, "2026-08-20", TEST_DIALS)).toBe(0.064);
    });

    it("reads the window's executions as one population, in seconds", () => {
      // The one slow execution is the slowest tenth of the ten, which a
      // ninetieth percentile reads past, whichever day it fell on.
      const state = emptyState();
      sealDay(state, "2026-08-19", samplesOf(Array(9).fill(1024)));
      sealDay(state, "2026-08-20", samplesOf([8192]));
      expect(costSeconds(state, "2026-08-20", TEST_DIALS)).toBe(1.024);
    });

    it("weighs a slow day by how many executions it holds", () => {
      // A slow day decides the cost once it holds more than a tenth of
      // the window's executions, and not before.
      const fast = Array(100).fill(1024);
      const slowDay = dayBefore("2026-08-20", TEST_DIALS.COST_WINDOW_DAYS - 1);
      const few = emptyState();
      sealDay(few, slowDay, samplesOf(Array(11).fill(8192)));
      sealDay(few, "2026-08-20", samplesOf(fast));
      expect(costSeconds(few, "2026-08-20", TEST_DIALS)).toBe(1.024);
      const many = emptyState();
      sealDay(many, slowDay, samplesOf(Array(12).fill(8192)));
      sealDay(many, "2026-08-20", samplesOf(fast));
      expect(costSeconds(many, "2026-08-20", TEST_DIALS)).toBe(8.192);
    });

    it("forgets a day past the window", () => {
      const state = emptyState();
      sealDay(state, "2026-08-01", samplesOf([9000]));
      expect(costSeconds(state, "2026-08-20", TEST_DIALS)).toBe(0);
    });
  });

  describe("trimming", () => {
    it("drops the days each window has passed", () => {
      const state = emptyState();
      state.runsByDay["2026-01-01"] = 1;
      state.runsByDay["2026-08-20"] = 1;
      state.mainFailuresByDay["2026-01-01"] = 1;
      state.mainFailuresByDay["2026-08-20"] = 1;
      sealDay(state, "2026-01-01", samplesOf([10]));
      trimWindows(state, "2026-08-20", TEST_DIALS);
      expect(Object.keys(state.runsByDay)).toEqual(["2026-08-20"]);
      expect(Object.keys(state.mainFailuresByDay)).toEqual(["2026-08-20"]);
      expect(Object.keys(state.costByDay)).toEqual([]);
    });

    it("drops a failure on the default branch nothing has judged", () => {
      // A failure waits here for a later run to pass the test, and a
      // test the branch does not go red for is one no such run has to
      // arrive for. Nothing would bound this otherwise.
      const state = emptyState();
      state.pendingMain = [
        { day: "2026-01-01", commit: "old", source: "main" },
        { day: "2026-08-19", commit: "new", source: "main" },
      ];
      trimWindows(state, "2026-08-20", TEST_DIALS);
      expect(state.pendingMain.map((pending) => pending.commit)).toEqual([
        "new",
      ]);
    });
  });

  describe("days", () => {
    it("counts calendar days between two of them", () => {
      expect(daysBetween("2026-08-19", "2026-08-20")).toBe(1);
      expect(daysBetween("2026-08-20", "2026-08-20")).toBe(0);
      expect(daysBetween("2026-02-28", "2026-03-01")).toBe(1);
    });
  });
});

/**
 * The ninetieth percentile of a list, by nearest rank, worked out here
 * rather than through the module under test so that the two are two
 * answers to compare.
 */
function exactPercentile90(values: readonly number[]): number {
  if (values.length === 0) return 0;
  const sorted = [...values].sort((a, b) => a - b);
  return sorted[Math.max(0, Math.ceil(0.9 * sorted.length) - 1)]!;
}

function dayBefore(day: string, ago: number): string {
  const stamp = Date.parse(`${day}T00:00:00Z`) - ago * 86_400_000;
  return new Date(stamp).toISOString().slice(0, 10);
}

/**
 * A population of durations with repeats and no order to it, spread over
 * several doublings so that the buckets it lands in are far apart.
 */
function scattered(length: number): number[] {
  return Array.from({ length }, (_, i) => ((i * 37) % 211 + 1) ** 2);
}

describe("a day's sample of its runs", () => {
  it("counts every run it is given", () => {
    const samples = samplesOf([30, 10, 20, 20]);
    expect(samples.counts.reduce((sum, each) => sum + each, 0)).toBe(4);
  });

  it("reads a duration on a bucket's bound as that duration", () => {
    for (const ms of [1, 2, 1024, 4096, 2 ** 20]) {
      expect(sampledPercentile90(samplesOf([ms]))).toBe(ms);
    }
  });

  it("reads a duration no lower than itself, and under a bucket above", () => {
    // The bound a cost is read at covers every duration the bucket
    // counts, and is within one bucket's width of each of them.
    const width = 2 ** (1 / COST_BUCKETS_PER_DOUBLING);
    for (let ms = 1; ms < 100_000; ms = Math.ceil(ms * 1.07) + 0.5) {
      const read = sampledPercentile90(samplesOf([ms]));
      expect(read).toBeGreaterThanOrEqual(ms);
      expect(read).toBeLessThan(ms * width);
    }
  });

  it("reads a run of a millisecond or less as a millisecond", () => {
    expect(sampledPercentile90(samplesOf([0, 0.5, 1]))).toBe(1);
  });

  it("reads the percentile at or above the exact one, within a bucket", () => {
    const width = 2 ** (1 / COST_BUCKETS_PER_DOUBLING);
    for (const length of [1, 9, 10, 11, 64, 65, 1000]) {
      const durations = scattered(length);
      const exact = exactPercentile90(durations);
      const read = sampledPercentile90(samplesOf(durations));
      expect(read).toBeGreaterThanOrEqual(exact);
      expect(read).toBeLessThan(exact * width);
    }
  });

  it("has no percentile for a day nothing ran on", () => {
    expect(sampledPercentile90(samplesOf([]))).toBe(0);
  });
});

describe("orderDay()", () => {
  it("gives the day a seed names", () => {
    expect(orderDay(20260820)).toBe("2026-08-20");
  });

  it("gives no day for a seed that names none, or for no seed", () => {
    expect(orderDay(20261340)).toBeUndefined();
    expect(orderDay(2026082)).toBeUndefined();
    expect(orderDay(-20260820)).toBeUndefined();
    expect(orderDay(undefined)).toBeUndefined();
  });
});

describe("the ninetieth percentile of a list", () => {
  it("answers by nearest rank", () => {
    // Each size is checked against the nearest rank worked out
    // separately, since an off-by-one here moves every charge the lane
    // model reads.
    for (let size = 1; size <= 40; size++) {
      const values = Array.from({ length: size }, (_, i) => (i + 1) * 10);
      expect(percentile90(values)).toBe(exactPercentile90(values));
    }
  });

  it("has no percentile for a list of nothing", () => {
    expect(percentile90([])).toBe(0);
  });
});

describe("mergeSamples()", () => {
  it("counts the runs of both", () => {
    const a = samplesOf([10, 40]);
    const b = samplesOf([20, 30]);
    expect(mergeSamples(a, b)).toEqual(samplesOf([10, 20, 30, 40]));
  });

  it("counts what accumulating the whole would have, at every cut", () => {
    // The property a fold reading a day in parts rests on, shown over a
    // population rather than asserted: what the merge counts cannot
    // depend on where the day was divided.
    const whole = scattered(256);
    const direct = samplesOf(whole);
    for (let at = 0; at <= whole.length; at++) {
      expect(
        mergeSamples(samplesOf(whole.slice(0, at)), samplesOf(whole.slice(at))),
      ).toEqual(direct);
    }
  });

  it("counts the same over any number of parts", () => {
    // A fold merges each batch into what it holds, so the parts arrive
    // one at a time and every merge but the first is against a merge.
    const whole = scattered(256);
    const cuts = [0, 1, 13, 64, 65, whole.length];
    let merged = samplesOf([]);
    for (let part = 1; part < cuts.length; part++) {
      merged = mergeSamples(
        merged,
        samplesOf(whole.slice(cuts[part - 1], cuts[part])),
      );
    }
    expect(merged).toEqual(samplesOf(whole));
  });

  it("leaves both sides as they were", () => {
    const a = samplesOf([10, 40]);
    const b = samplesOf([2]);
    mergeSamples(a, b);
    expect(a).toEqual(samplesOf([10, 40]));
    expect(b).toEqual(samplesOf([2]));
  });
});

describe("sealDay()", () => {
  it("writes nothing for a day with no runs in it", () => {
    const state = emptyState();
    sealDay(state, "2026-08-20", samplesOf([]));
    expect(state.costByDay["2026-08-20"]).toBeUndefined();
  });

  it("leaves the other days these rules sealed where they are", () => {
    // Sealing clears what another set of rules left, and every day this
    // set sealed is not that.
    const state = emptyState();
    sealDay(state, "2026-08-19", samplesOf([1024]));
    sealDay(state, "2026-08-20", samplesOf([16]));
    expect(Object.keys(state.costByDay).sort())
      .toEqual(["2026-08-19", "2026-08-20"]);
    expect(costSeconds(state, "2026-08-20", TEST_DIALS)).toBe(1.024);
  });

  it("keeps the sample it was handed out of the state it wrote", () => {
    const state = emptyState();
    const batch = samplesOf([10, 20]);
    sealDay(state, "2026-08-20", batch);
    sampleDuration(batch, 900);
    expect(state.costByDay["2026-08-20"]).toEqual({
      ...samplesOf([10, 20]),
      rule: COST_RULE,
    });
  });
});

describe("readCostsForward()", () => {
  /** A state holding one day in a shape an earlier set of rules stored. */
  const held = (stored: unknown): IdentityState => {
    const state = emptyState();
    (state.costByDay as Record<string, unknown>)["2026-08-20"] = stored;
    return state;
  };

  it("gives back the cost a day carrying a percentile was giving", () => {
    for (const count of [1, 45, 10_000]) {
      const state = held({ p90: 4096, count });
      readCostsForward(state);
      expect(costSeconds(state, "2026-08-20", TEST_DIALS)).toBe(4.096);
    }
  });

  it("counts the runs a day kept only the slowest of at the least kept", () => {
    // Every run that was not kept was no slower than the least that
    // was, so counting it there reads the day at or above what it was.
    // The rank is taken over every run: the three kept alone would read
    // at the slowest of them.
    const state = held({ slowest: [2048, 4096, 4096], count: 20 });
    readCostsForward(state);
    expect(state.costByDay["2026-08-20"]).toEqual(
      samplesOf([...Array(18).fill(2048), 4096, 4096]),
    );
    expect(costSeconds(state, "2026-08-20", TEST_DIALS)).toBe(2.048);
  });

  it("reads a day kept whole as the runs it kept, under its own rules", () => {
    const state = held({ slowest: [16, 1024, 1024], count: 3, rule: 7 });
    readCostsForward(state);
    expect(state.costByDay["2026-08-20"]).toEqual({
      ...samplesOf([16, 1024, 1024]),
      rule: 7,
    });
  });

  it("keeps a day these rules stored as its slowest runs beside new ones", () => {
    // How a day was stored is not which executions it holds, so a day
    // these rules sealed before they counted by bucket stays in the
    // window, and its slow runs weigh against the new day's fast ones.
    const state = emptyState();
    (state.costByDay as Record<string, unknown>)["2026-08-19"] = {
      slowest: Array(12).fill(8192),
      count: 12,
      rule: COST_RULE,
    };
    readCostsForward(state);
    sealDay(state, "2026-08-20", samplesOf(Array(100).fill(1024)));
    expect(Object.keys(state.costByDay).sort())
      .toEqual(["2026-08-19", "2026-08-20"]);
    expect(costSeconds(state, "2026-08-20", TEST_DIALS)).toBe(8.192);
  });

  it("gives way to the day these rules seal, on the same day", () => {
    // The figures it carries are ones an earlier set of rules produced,
    // so the part of the day that lands under these replaces them rather
    // than joining them.
    for (
      const stored of [{ p90: 32_768, count: 45 }, {
        slowest: [32_768],
        count: 45,
      }]
    ) {
      const state = held(stored);
      readCostsForward(state);
      sealDay(state, "2026-08-20", samplesOf([16, 32]));
      expect(costSeconds(state, "2026-08-20", TEST_DIALS)).toBe(0.032);
    }
  });

  it("reads a day whose stored figures are not numbers as empty", () => {
    // The read of one such day ends that day rather than the state it
    // sits in, which the aggregate reports rather than throwing over.
    for (
      const stored of [
        { p90: 4000 },
        { p90: 4000, count: 2.5 },
        { p90: 4000, count: -1 },
        { p90: "slow", count: 45 },
        { slowest: [], count: 3 },
        { slowest: "fast", count: 3 },
        { slowest: [10, "slow"], count: 3 },
        { slowest: [10, 20], count: 1 },
        { counts: [1] },
        { lowest: 1.5, counts: [1] },
        { lowest: -1, counts: [1] },
        { lowest: 0, counts: "1" },
        { lowest: 0, counts: [1, -1] },
        { lowest: 0, counts: [0.5] },
      ]
    ) {
      const state = held(stored);
      readCostsForward(state);
      expect(state.costByDay["2026-08-20"]).toEqual(samplesOf([]));
      expect(costSeconds(state, "2026-08-20", TEST_DIALS)).toBe(0);
    }
  });

  it("reads a day that is not a record of figures as an empty one", () => {
    // A state is read back through this before anything has looked at
    // what it holds, and the reader of a stored aggregate reports one it
    // cannot read rather than ending over it. A day holding a string
    // would end it here.
    for (const stored of ["slowest", 7, null, true]) {
      const state = held(stored);
      readCostsForward(state);
      expect(state.costByDay["2026-08-20"]).toEqual(samplesOf([]));
    }
  });

  it("reads days that are not a record at all as none", () => {
    for (const stored of ["days", 7, [], null]) {
      const state = emptyState();
      (state as { costByDay: unknown }).costByDay = stored;
      readCostsForward(state);
      expect(state.costByDay).toEqual({});
    }
  });

  it("reads a state carrying no days at all as carrying none", () => {
    // The aggregate reports a state it cannot read rather than throwing
    // partway through one.
    const state = emptyState();
    delete (state as { costByDay?: unknown }).costByDay;
    readCostsForward(state);
    expect(state.costByDay).toEqual({});
  });

  it("leaves a day that already carries its samples alone", () => {
    const state = emptyState();
    sealDay(state, "2026-08-20", samplesOf([10, 20, 900]));
    const kept = state.costByDay["2026-08-20"];
    readCostsForward(state);
    expect(state.costByDay["2026-08-20"]).toBe(kept);
  });
});

describe("a day another set of cost rules sealed", () => {
  /** A state holding one day of executions, sealed by no known set. */
  const sealedBefore = (day: string, ms: number): IdentityState => {
    const state = emptyState();
    state.costByDay[day] = samplesOf(Array.from({ length: 20 }, () => ms));
    return state;
  };

  it("answers while these rules have sealed nothing", () => {
    // A test that has not passed since the rules changed has only what
    // the earlier ones measured, and that is a better answer than none.
    const state = sealedBefore("2026-08-20", 262_144);
    expect(costSeconds(state, "2026-08-20", TEST_DIALS)).toBe(262.144);
  });

  it("stops answering once these rules have sealed anything", () => {
    // Read beside the day these rules sealed, the earlier day's twenty
    // executions would be most of the window and would decide the cost,
    // so this says the day is out of the reckoning rather than merely
    // outweighed.
    const state = sealedBefore("2026-08-20", 262_144);
    sealDay(state, "2026-08-20", samplesOf([16_384, 16_384]));
    expect(costSeconds(state, "2026-08-20", TEST_DIALS)).toBe(16.384);
  });

  it("stops answering on a day of its own, not only on the same day", () => {
    // A record of an older day can reach the store late, so the day
    // these rules seal need not be the newest the state holds. Left
    // behind, the earlier rules' figure would come back the moment the
    // sealed day aged out from under it.
    const state = sealedBefore("2026-08-19", 262_144);
    state.costByDay["2026-08-20"] = samplesOf([262_144, 262_144]);
    sealDay(state, "2026-08-19", samplesOf([1024, 1024]));
    expect(costSeconds(state, "2026-08-20", TEST_DIALS)).toBe(1.024);
    trimWindows(state, "2026-08-27", TEST_DIALS);
    expect(costSeconds(state, "2026-08-27", TEST_DIALS)).toBe(0);
  });

  it("gives way to a day these rules sealed under any other stamp", () => {
    // Nothing orders the stamps; a day answers as one of these days or
    // it does not.
    for (const rule of [undefined, COST_RULE - 1, COST_RULE + 1]) {
      const state = sealedBefore("2026-08-20", 262_144);
      const day = state.costByDay["2026-08-20"]!;
      if (rule === undefined) delete day.rule;
      else day.rule = rule;
      sealDay(state, "2026-08-20", samplesOf([1024]));
      expect(costSeconds(state, "2026-08-20", TEST_DIALS)).toBe(1.024);
    }
    const held = sealedBefore("2026-08-20", 262_144);
    held.costByDay["2026-08-20"]!.rule = COST_RULE;
    sealDay(held, "2026-08-20", samplesOf([1024]));
    expect(costSeconds(held, "2026-08-20", TEST_DIALS)).toBe(262.144);
  });

  it("ages out of the window as a day these rules sealed does", () => {
    const inside = sealedBefore(
      dayBefore("2026-08-20", TEST_DIALS.COST_WINDOW_DAYS),
      262_144,
    );
    trimWindows(inside, "2026-08-20", TEST_DIALS);
    expect(costSeconds(inside, "2026-08-20", TEST_DIALS)).toBe(262.144);
    const past = sealedBefore(
      dayBefore("2026-08-20", TEST_DIALS.COST_WINDOW_DAYS + 1),
      262_144,
    );
    trimWindows(past, "2026-08-20", TEST_DIALS);
    expect(costSeconds(past, "2026-08-20", TEST_DIALS)).toBe(0);
  });
});

describe("flakeCounts()", () => {
  it("reports both halves of the share, so a reader can weigh it", () => {
    const state = emptyState();
    state.runsByDay["2026-08-20"] = 200;
    state.flakesByDay["2026-08-20"] = 10;
    expect(flakeCounts(state, "2026-08-20", TEST_DIALS)).toEqual({
      flakes: 10,
      runs: 200,
    });
  });

  it("counts neither half from a day the window cannot reach", () => {
    const state = emptyState();
    state.runsByDay["2026-08-20"] = 200;
    state.flakesByDay["2026-08-20"] = 10;
    state.runsByDay["2020-01-01"] = 9000;
    state.flakesByDay["2020-01-01"] = 500;
    expect(flakeCounts(state, "2026-08-20", TEST_DIALS)).toEqual({
      flakes: 10,
      runs: 200,
    });
  });
});

describe("flakeRate()", () => {
  it("counts flakes against the runs they happened among", () => {
    const state = emptyState();
    state.runsByDay["2026-08-20"] = 200;
    state.flakesByDay["2026-08-20"] = 10;
    expect(flakeRate(state, "2026-08-20", TEST_DIALS)).toBe(10 / 200);
  });

  it("keeps a flake whose pass has aged out of the window", () => {
    // A disagreement is a pass and a failure at one commit, and the two
    // can be days apart. Where the pass falls outside the window and the
    // failure inside it, the window holds a disagreement with no pass
    // beside it, and the share reads at its ceiling until the test runs
    // again.
    const passed = dayBefore("2026-08-20", TEST_DIALS.FLAKE_WINDOW_DAYS + 1);
    const failed = dayBefore("2026-08-20", TEST_DIALS.FLAKE_WINDOW_DAYS - 1);
    const state = stateFrom([
      saw("pass", { day: passed, commit: "c1", place: "pr" }),
      saw("fail", { day: failed, commit: "c1", place: "pr" }),
    ]);
    expect(flakeCounts(state, failed, TEST_DIALS)).toEqual({
      flakes: 1,
      runs: 2,
    });
    trimWindows(state, "2026-08-20", TEST_DIALS);
    expect(flakeCounts(state, "2026-08-20", TEST_DIALS)).toEqual({
      flakes: 1,
      runs: 1,
    });
    expect(flakeRate(state, "2026-08-20", TEST_DIALS)).toBe(1);
  });

  it("counts a disagreement for less as the test settles after it", () => {
    // The same counts on both, and not the same test. One disagreed and
    // has passed since; the other passed and has just disagreed. A share
    // that summed the window flat would call them equally flaky.
    const today = "2026-08-20";
    const settled = emptyState();
    settled.runsByDay["2026-07-23"] = 2;
    settled.flakesByDay["2026-07-23"] = 2;
    settled.runsByDay[today] = 200;

    const started = emptyState();
    started.runsByDay["2026-07-23"] = 200;
    started.runsByDay[today] = 2;
    started.flakesByDay[today] = 2;

    expect(flakeCounts(settled, today, TEST_DIALS)).toEqual(
      flakeCounts(started, today, TEST_DIALS),
    );
    expect(flakeRate(settled, today, TEST_DIALS)).toBeLessThan(
      flakeRate(started, today, TEST_DIALS),
    );
  });

  it("holds a test out until it has settled for long enough", () => {
    // Forty disagreements among a hundred runs in one day. It goes on
    // running on the default branch and never disagrees again, and what
    // brings it back is those runs together with the age of what it did.
    const state = emptyState();
    state.runsByDay["2026-08-20"] = 100;
    state.flakesByDay["2026-08-20"] = 40;
    expect(flakeRate(state, "2026-08-20", TEST_DIALS)).toBeGreaterThan(
      TEST_DIALS.FLAKE_EXCLUSION_RATE,
    );
    for (let day = 21; day <= 23; day++) {
      state.runsByDay[`2026-08-${day}`] = 100;
    }
    expect(flakeRate(state, "2026-08-23", TEST_DIALS)).toBeGreaterThan(
      TEST_DIALS.FLAKE_EXCLUSION_RATE,
    );
    for (let day = 24; day <= 30; day++) {
      state.runsByDay[`2026-08-${day}`] = 100;
    }
    expect(flakeRate(state, "2026-08-30", TEST_DIALS)).toBeLessThan(
      TEST_DIALS.FLAKE_EXCLUSION_RATE,
    );
  });

  it("tells two tests apart that fail only ever as flakes", () => {
    // Every failure either of these has is a flake, so a share of their
    // failures reads them both as wholly unreliable. What separates them
    // is how much of the time they pass.
    const noisy = emptyState();
    noisy.runsByDay["2026-08-20"] = 20;
    noisy.failuresByDay["2026-08-20"] = 10;
    noisy.flakesByDay["2026-08-20"] = 10;
    const reliable = emptyState();
    reliable.runsByDay["2026-08-20"] = 10000;
    reliable.failuresByDay["2026-08-20"] = 1;
    reliable.flakesByDay["2026-08-20"] = 1;
    expect(flakeRate(noisy, "2026-08-20", TEST_DIALS)).toBeGreaterThan(
      TEST_DIALS.FLAKE_EXCLUSION_RATE,
    );
    expect(flakeRate(reliable, "2026-08-20", TEST_DIALS)).toBeLessThan(
      TEST_DIALS.FLAKE_EXCLUSION_RATE,
    );
  });

  it("falls as the test goes on passing", () => {
    const state = emptyState();
    state.runsByDay["2026-08-20"] = 4;
    state.flakesByDay["2026-08-20"] = 2;
    const held = flakeRate(state, "2026-08-20", TEST_DIALS);
    expect(held).toBeGreaterThan(TEST_DIALS.FLAKE_EXCLUSION_RATE);
    state.runsByDay["2026-08-21"] = 400;
    expect(flakeRate(state, "2026-08-21", TEST_DIALS)).toBeLessThan(
      TEST_DIALS.FLAKE_EXCLUSION_RATE,
    );
  });

  it("counts only the days inside the window", () => {
    const state = emptyState();
    state.runsByDay["2026-08-20"] = 20;
    state.flakesByDay["2026-08-20"] = 1;
    // Far enough back that the window cannot reach it, so neither its
    // runs nor its flakes are in the share.
    state.runsByDay["2020-01-01"] = 10000;
    state.flakesByDay["2020-01-01"] = 500;
    expect(flakeRate(state, "2026-08-20", TEST_DIALS)).toBe(1 / 20);
  });

  it("is zero for a test that has never flaked", () => {
    const state = emptyState();
    state.runsByDay["2026-08-20"] = 50;
    state.failuresByDay["2026-08-20"] = 5;
    expect(flakeRate(state, "2026-08-20", TEST_DIALS)).toBe(0);
    expect(flakeRate(emptyState(), "2026-08-20", TEST_DIALS)).toBe(0);
  });
});

describe("a main failure resolved in a later batch", () => {
  it("is a flake when the same commit later passes", () => {
    // The two runs of one commit can arrive in separate batches, so the
    // same-commit check inside a batch does not see this pair. Dropping
    // the pending failure would lose the flake as well as the new real
    // test failure.
    const context = emptyContext();
    const first = foldObservations([saw("fail", { commit: "c1" })], {
      dials: TEST_DIALS,
      context,
    });
    const second = foldObservations([saw("pass", { commit: "c1" })], {
      dials: TEST_DIALS,
      context,
      prior: first,
    });
    const state = second.get(KEY)!;
    expect(state.flakesByDay["2026-08-20"]).toBe(1);
    // A flake at one commit is not a new real test failure: nothing was
    // fixed between the failure and the pass, because there is nothing
    // between them.
    expect(state.mainCatches).toBe(0);
  });

  it("is a new real test failure when a later commit passes", () => {
    const context = emptyContext();
    const first = foldObservations([saw("fail", { commit: "c1" })], {
      dials: TEST_DIALS,
      context,
    });
    const second = foldObservations([saw("pass", { commit: "c2" })], {
      dials: TEST_DIALS,
      context,
      prior: first,
    });
    const state = second.get(KEY)!;
    expect(state.flakesByDay["2026-08-20"]).toBeUndefined();
    expect(state.mainCatches).toBe(1);
  });

  it("is nothing at all when the failure is older than the window", () => {
    // A failure nothing has judged for the longest window a state keeps
    // is one the default branch has carried for that long, and the
    // change that passes now did not fix it. A fold resolves every
    // observation it reads before it ages anything, so the age is
    // checked here as well as in `trimWindows`.
    const context = emptyContext();
    const first = foldObservations([
      saw("fail", { commit: "c1", day: "2026-01-01" }),
    ], { dials: TEST_DIALS, context });
    const second = foldObservations([
      saw("pass", { commit: "c2", day: "2026-08-20" }),
    ], { dials: TEST_DIALS, context, prior: first });
    const state = second.get(KEY)!;
    expect(state.mainCatches).toBe(0);
    expect(state.flakesByDay["2026-01-01"]).toBeUndefined();
    // And the wait is over either way, so nothing keeps accumulating.
    expect(state.pendingMain).toEqual([]);
  });
});

/**
 * `count` branches named by successive letters from `first`, so that the
 * crowds below are sized by `ENVIRONMENTAL_MIN_SOURCES` rather than by
 * any one value of it.
 */
function branches(count: number, first = "a"): string[] {
  return Array.from(
    { length: count },
    (_, i) => String.fromCharCode(first.charCodeAt(0) + i),
  );
}

/** The fewest sources a failure has to appear across to be environmental. */
const CROWD = TEST_DIALS.ENVIRONMENTAL_MIN_SOURCES;

describe("a failure seen from many places at once", () => {
  it("is environmental, and credits nobody, when the sources are near", () => {
    // A crowd of sources failing within the breadth window is the
    // environment breaking, not the test having that many separate new
    // real test failures.
    const sources = ["main", ...branches(CROWD - 1)];
    const folded = foldObservations(
      sources.map((source) =>
        saw("fail", { source, place: "pr", commit: `c-${source}` })
      ),
      { dials: TEST_DIALS, prior: holding() },
    );
    const state = folded.get(KEY)!;
    expect(state.prCatches).toBe(0);
  });

  it("credits each of them when the crowd is one short", () => {
    const sources = branches(CROWD - 1);
    const folded = foldObservations(
      sources.map((source) =>
        saw("fail", { source, place: "pr", commit: `c-${source}` })
      ),
      { dials: TEST_DIALS, prior: holding() },
    );
    expect(folded.get(KEY)!.prCatches).toBe(sources.length);
  });

  it("counts a failure outside the window as a separate one", () => {
    // A crowd of sources, but one of them failed long enough ago that the
    // breadth window cannot reach it, so it is not part of the crowd.
    const near = branches(CROWD - 1).map((source) =>
      saw("fail", {
        source,
        place: "pr",
        commit: `c-${source}`,
        day: "2026-08-20",
      })
    );
    const farDay = dayBefore(
      "2026-08-20",
      TEST_DIALS.NEW_REAL_TEST_FAILURE_BREADTH_WINDOW_DAYS + 1,
    );
    const far = saw("fail", {
      source: "far",
      place: "pr",
      commit: "c-far",
      day: farDay,
      startedAt: `${farDay}T00:00:00.000Z`,
    });
    const folded = foldObservations([far, ...near], {
      dials: TEST_DIALS,
      prior: holding(),
    });
    const state = folded.get(KEY)!;
    expect(state.failuresByDay[farDay]).toBe(1);
    expect(state.failuresByDay["2026-08-20"]).toBe(CROWD - 1);
    // A crowd in all, but never all at once, so each is a new real test
    // failure.
    expect(state.prCatches).toBe(CROWD);
  });
});

describe("a failure the default branch was already failing", () => {
  /**
   * The default branch passing at `c0` and later at `c2`, failing at
   * `c1` between them, and a pull request failing at a commit of its own
   * from each of `explained` while it was failing and from each of
   * `independent` before it broke.
   */
  function breakage(
    explained: readonly string[],
    independent: readonly string[],
  ): Observation[] {
    let minute = 0;
    const at = () => `2026-08-20T00:${String(minute++).padStart(2, "0")}:00Z`;
    const onBranch = (source: string) =>
      saw("fail", {
        source,
        place: "pr",
        commit: `c-${source}`,
        startedAt: at(),
      });
    return [
      saw("pass", { commit: "c0", startedAt: at() }),
      ...independent.map(onBranch),
      saw("fail", { commit: "c1", startedAt: at() }),
      ...explained.map(onBranch),
      saw("pass", { commit: "c2", startedAt: at() }),
    ];
  }

  it("does not count the pull requests that carried it as sources", () => {
    // A pull request's run tests its merge into the default branch, so
    // while that branch is red every pull request running the test fails
    // it. The default branch and the branches it does not explain are one
    // short of a crowd; counted, the two that carried its breakage would
    // read the default branch's own escape as the environment breaking.
    const state = foldObservations(
      breakage(["a", "b"], branches(CROWD - 2, "c")),
      { dials: TEST_DIALS },
    ).get(KEY)!;
    expect(state.mainCatches).toBe(1);
    expect(state.prCatches).toBe(CROWD - 2);
    expect(state.failuresByDay["2026-08-20"]).toBe(CROWD + 1);
  });

  it("still reads a failure on enough other branches as environmental", () => {
    // The default branch and the branches it does not explain are a
    // crowd, which is the environment however many pull requests the
    // default branch's breakage also reached.
    const state = foldObservations(
      breakage(["a", "b"], branches(CROWD - 1, "c")),
      { dials: TEST_DIALS },
    ).get(KEY)!;
    expect(state.mainCatches).toBe(0);
    expect(state.prCatches).toBe(0);
  });

  it("credits once an outage the default branch saw first", () => {
    // Nothing tells a failure the default branch's code caused from one
    // its environment did while that branch is the one failing, so the
    // branches it reaches meanwhile say nothing either way, and the
    // breakage is the default branch's one new real test failure.
    const state = foldObservations(
      breakage(["a", "b", "c", "d", "e", "f"], []),
      { dials: TEST_DIALS },
    ).get(KEY)!;
    expect(state.mainCatches).toBe(1);
    expect(state.prCatches).toBe(0);
  });

  it("keeps what it marked for the batches after it", () => {
    // Batch two's branches failing on their own, with the default branch,
    // are one short of a crowd. Read without the marks batch one left,
    // the two branches that carried the default branch's breakage would
    // make them a crowd.
    const context = emptyContext();
    const first = foldObservations(breakage(["a", "b"], []), {
      dials: TEST_DIALS,
      context,
    });
    const carried = parseContext(serializeContext(context), TEST_DIALS);
    const second = foldObservations(
      branches(CROWD - 2, "c").map((source) =>
        saw("fail", {
          source,
          place: "pr",
          commit: `c-${source}`,
          startedAt: "2026-08-20T01:00:00Z",
        })
      ),
      { dials: TEST_DIALS, context: carried, prior: first },
    );
    const state = second.get(KEY)!;
    expect(state.mainCatches).toBe(1);
    expect(state.prCatches).toBe(CROWD - 2);
  });

  it("goes on counting the default branch's own failures", () => {
    // The default branch failed from the 16th to the 19th, so its failure
    // on the 19th is inside the window of the branches failing on the
    // 20th, and makes them a crowd.
    const day = (date: string, minute = 0) => ({
      day: date,
      startedAt: `${date}T00:${String(minute).padStart(2, "0")}:00Z`,
    });
    const state = foldObservations([
      saw("pass", { commit: "c0", ...day("2026-08-16") }),
      saw("fail", { commit: "c1", ...day("2026-08-16", 1) }),
      saw("fail", { commit: "c2", ...day("2026-08-19") }),
      saw("pass", { commit: "c3", ...day("2026-08-19", 1) }),
      ...branches(CROWD - 1, "c").map((source) =>
        saw("fail", {
          source,
          place: "pr",
          commit: `c-${source}`,
          ...day("2026-08-20"),
        })
      ),
    ], { dials: TEST_DIALS }).get(KEY)!;
    expect(state.prCatches).toBe(0);
  });
});

describe("a run that newly breaks a crowd of tests", () => {
  /** As many distinct identities as asked for. */
  function crowdOf(count: number, name = "case"): TestIdentity[] {
    return Array.from(
      { length: count },
      (_, i) => ({ k: "unit", s: "memory", n: `${name} ${i}` }),
    );
  }

  /** Every one of `tests` failing in one run on a pull request. */
  function failing(
    tests: readonly TestIdentity[],
    fields: Partial<Observation> = {},
  ): Observation[] {
    return tests.map((test) =>
      saw("fail", { test, place: "pr", source: "branch", ...fields })
    );
  }

  /** Each test's new real test failures, wherever they happened. */
  function newRealTestFailuresOf(
    folded: Map<string, IdentityState>,
    tests: readonly TestIdentity[],
  ): number[] {
    return tests.map((test) => {
      const state = folded.get(testIdentityKey(test));
      return (state?.localCatches ?? 0) + (state?.prCatches ?? 0) +
        (state?.mainCatches ?? 0);
    });
  }

  it("credits none of them, and still counts each failure", () => {
    // Whichever of them a change runs sees the breakage, so it says
    // nothing about any one of them.
    const crowd = crowdOf(TEST_DIALS.MASS_FAILURE_MIN_IDENTITIES);
    const folded = foldObservations(failing(crowd), {
      dials: TEST_DIALS,
      prior: holding(crowd),
    });
    expect(newRealTestFailuresOf(folded, crowd)).toEqual(crowd.map(() => 0));
    for (const test of crowd) {
      const state = folded.get(testIdentityKey(test))!;
      expect(state.failuresByDay["2026-08-20"]).toBe(1);
      expect(state.sources).toEqual([]);
      expect(state.lastCatch).toBeUndefined();
    }
  });

  it("still counts each of them as failing on main when the run is on main", () => {
    // The count says the test failed there, whatever made it fail.
    const crowd = crowdOf(TEST_DIALS.MASS_FAILURE_MIN_IDENTITIES);
    const folded = foldObservations(
      failing(crowd, { place: "main", source: "main" }),
      { dials: TEST_DIALS, prior: holding(crowd) },
    );
    for (const test of crowd) {
      expect(folded.get(testIdentityKey(test))!.mainFailuresByDay)
        .toEqual({ "2026-08-20": 1 });
    }
  });

  it("credits each of them when the crowd is one short", () => {
    const crowd = crowdOf(TEST_DIALS.MASS_FAILURE_MIN_IDENTITIES - 1);
    expect(
      newRealTestFailuresOf(
        foldObservations(failing(crowd), {
          dials: TEST_DIALS,
          prior: holding(crowd),
        }),
        crowd,
      ),
    )
      .toEqual(
        crowd.map(() => 1),
      );
  });

  it("counts an identity the run failed twice once", () => {
    const crowd = crowdOf(TEST_DIALS.MASS_FAILURE_MIN_IDENTITIES - 1);
    const folded = foldObservations([
      ...failing(crowd),
      ...failing(crowd.slice(0, 1)),
    ], { dials: TEST_DIALS, prior: holding(crowd) });
    expect(newRealTestFailuresOf(folded, crowd)).toEqual(crowd.map(() => 1));
  });

  it("does not count what the default branch was already failing", () => {
    // The default branch went red for a crowd before this run, and what
    // this run newly broke is the one test beside them.
    const red = crowdOf(TEST_DIALS.MASS_FAILURE_MIN_IDENTITIES, "red");
    const fresh = crowdOf(1, "fresh");
    const folded = foldObservations([
      ...red.map((test) => saw("fail", { test, commit: "m1" })),
      ...failing([...red, ...fresh], { commit: "c2" }),
    ], { dials: TEST_DIALS, prior: holding(fresh) });
    expect(newRealTestFailuresOf(folded, fresh)).toEqual([1]);
    expect(newRealTestFailuresOf(folded, red)).toEqual(red.map(() => 0));
  });

  it("does not count a test that disagreed with itself there", () => {
    const flaky = crowdOf(TEST_DIALS.MASS_FAILURE_MIN_IDENTITIES, "flaky");
    const fresh = crowdOf(1, "fresh");
    const folded = foldObservations([
      ...flaky.map((test) =>
        saw("pass", { test, place: "pr", source: "branch" })
      ),
      ...failing([...flaky, ...fresh]),
    ], { dials: TEST_DIALS, prior: holding([...flaky, ...fresh]) });
    expect(newRealTestFailuresOf(folded, fresh)).toEqual([1]);
  });

  it("counts what each source saw apart", () => {
    // A workstation names the commit its uncommitted changes sit on, so
    // two sources at one commit ran two different trees.
    const crowd = crowdOf(TEST_DIALS.MASS_FAILURE_MIN_IDENTITIES);
    const half = crowd.length / 2;
    const folded = foldObservations([
      ...failing(crowd.slice(0, half)),
      ...failing(crowd.slice(half), { place: "local", source: "someone" }),
    ], { dials: TEST_DIALS, prior: holding(crowd) });
    expect(newRealTestFailuresOf(folded, crowd)).toEqual(crowd.map(() => 1));
  });

  it("counts each run on one workstation at one commit apart", () => {
    // Each ran whatever uncommitted changes sat on top of the commit then.
    const crowd = crowdOf(TEST_DIALS.MASS_FAILURE_MIN_IDENTITIES - 1);
    const later = crowdOf(1, "later");
    const local = { place: "local" as const, source: "someone" };
    const folded = foldObservations([
      ...failing(crowd, { ...local, startedAt: "2026-08-20T01:00:00.000Z" }),
      ...failing(later, { ...local, startedAt: "2026-08-20T09:00:00.000Z" }),
    ], { dials: TEST_DIALS, prior: holding([...crowd, ...later]) });
    expect(newRealTestFailuresOf(folded, [...crowd, ...later])).toEqual(
      [...crowd, ...later].map(() => 1),
    );
  });

  it("does not count a failure the environment explains", () => {
    // Failing on enough sources at once reads as the environment, which
    // is no new real test failure whatever its run did.
    const shared = crowdOf(TEST_DIALS.MASS_FAILURE_MIN_IDENTITIES, "shared");
    const fresh = crowdOf(1, "fresh");
    const elsewhere = ["a", "b", "c", "d"].flatMap((source) =>
      failing(shared, { source, commit: `c-${source}` })
    );
    const folded = foldObservations([
      ...elsewhere,
      ...failing([...shared, ...fresh]),
    ], { dials: TEST_DIALS, prior: holding([...shared, ...fresh]) });
    expect(newRealTestFailuresOf(folded, fresh)).toEqual([1]);
  });

  it("counts what one source saw at each commit apart", () => {
    const crowd = crowdOf(TEST_DIALS.MASS_FAILURE_MIN_IDENTITIES);
    const half = crowd.length / 2;
    const folded = foldObservations([
      ...failing(crowd.slice(0, half), { commit: "c1" }),
      ...failing(crowd.slice(half), { commit: "c2" }),
    ], { dials: TEST_DIALS, prior: holding(crowd) });
    expect(newRealTestFailuresOf(folded, crowd)).toEqual(crowd.map(() => 1));
  });

  it("counts a test the default branch has not recorded toward the crowd", () => {
    // The run broke a crowd of tests, one of them a test only its branch
    // holds. That one is kept by no state, and is still part of the
    // breakage every test in the crowd sees.
    const held = crowdOf(TEST_DIALS.MASS_FAILURE_MIN_IDENTITIES - 1);
    const added = crowdOf(1, "added");
    const folded = foldObservations(failing([...held, ...added]), {
      dials: TEST_DIALS,
      prior: holding(held),
    });
    expect(newRealTestFailuresOf(folded, held)).toEqual(held.map(() => 0));
    expect(folded.has(testIdentityKey(added[0]!))).toBe(false);
  });

  it("reaches the part of a run that arrives in a later batch", () => {
    const crowd = crowdOf(TEST_DIALS.MASS_FAILURE_MIN_IDENTITIES + 1);
    const context = emptyContext();
    const first = foldObservations(failing(crowd.slice(0, -1)), {
      dials: TEST_DIALS,
      context,
      prior: holding(crowd),
    });
    const last = crowd.slice(-1);
    const second = foldObservations(failing(last), {
      dials: TEST_DIALS,
      context: parseContext(serializeContext(context), TEST_DIALS),
      prior: first,
    });
    expect(newRealTestFailuresOf(second, last)).toEqual([0]);
  });

  describe("on the default branch", () => {
    it("credits none of them when a later commit fixes them", () => {
      const crowd = crowdOf(TEST_DIALS.MASS_FAILURE_MIN_IDENTITIES);
      const folded = foldObservations([
        ...crowd.map((test) => saw("fail", { test, commit: "c1" })),
        ...crowd.map((test) => saw("pass", { test, commit: "c2" })),
      ], { dials: TEST_DIALS });
      expect(newRealTestFailuresOf(folded, crowd)).toEqual(crowd.map(() => 0));
      expect(folded.get(testIdentityKey(crowd[0]!))!.pendingMain).toEqual([]);
    });

    it("credits each of them when the crowd is one short", () => {
      const crowd = crowdOf(TEST_DIALS.MASS_FAILURE_MIN_IDENTITIES - 1);
      const folded = foldObservations([
        ...crowd.map((test) => saw("fail", { test, commit: "c1" })),
        ...crowd.map((test) => saw("pass", { test, commit: "c2" })),
      ], { dials: TEST_DIALS });
      expect(newRealTestFailuresOf(folded, crowd)).toEqual(crowd.map(() => 1));
    });

    it("keeps the breakage a crowd while the branch goes on failing", () => {
      // A pass judges only the failures in its own order, and the order
      // moves on with the day, so the first failure it reads can be one
      // that continued the breakage rather than the one that began it.
      const crowd = crowdOf(TEST_DIALS.MASS_FAILURE_MIN_IDENTITIES);
      const folded = foldObservations([
        ...crowd.map((test) => saw("fail", { test, commit: "c1", seed: 1 })),
        ...crowd.map((test) => saw("fail", { test, commit: "c2", seed: 2 })),
        ...crowd.map((test) => saw("pass", { test, commit: "c3", seed: 2 })),
      ], { dials: TEST_DIALS });
      expect(newRealTestFailuresOf(folded, crowd)).toEqual(crowd.map(() => 0));
    });

    it("credits none of them when a later run fixes them", () => {
      // The waiting failures travel in the stored aggregate, and the run
      // that judges them can be a later publisher run altogether.
      const crowd = crowdOf(TEST_DIALS.MASS_FAILURE_MIN_IDENTITIES);
      const first = foldObservations(
        crowd.map((test) => saw("fail", { test, commit: "c1" })),
        { dials: TEST_DIALS },
      );
      const stored: Map<string, IdentityState> = new Map(
        Object.entries(JSON.parse(JSON.stringify(Object.fromEntries(first)))),
      );
      const second = foldObservations(
        crowd.map((test) => saw("pass", { test, commit: "c2" })),
        { dials: TEST_DIALS, prior: stored },
      );
      expect(newRealTestFailuresOf(second, crowd)).toEqual(crowd.map(() => 0));
    });

    it("judges a breakage after a pass in another order by its own run", () => {
      // A pass in another order leaves what was waiting where it is, and
      // what it left is not part of the breakage that follows.
      const crowd = crowdOf(TEST_DIALS.MASS_FAILURE_MIN_IDENTITIES);
      const alone = crowd[0]!;
      const folded = foldObservations([
        saw("fail", { test: alone, commit: "c0", seed: 1 }),
        ...crowd.map((test) => saw("pass", { test, commit: "c1", seed: 2 })),
        ...crowd.map((test) => saw("fail", { test, commit: "c2", seed: 2 })),
        ...crowd.map((test) => saw("pass", { test, commit: "c3", seed: 2 })),
      ], { dials: TEST_DIALS });
      expect(newRealTestFailuresOf(folded, crowd)).toEqual(crowd.map(() => 0));

      const lone = foldObservations([
        ...crowd.map((test) => saw("fail", { test, commit: "c0", seed: 1 })),
        ...crowd.map((test) => saw("pass", { test, commit: "c1", seed: 2 })),
        saw("fail", { test: alone, commit: "c2", seed: 2 }),
        saw("pass", { test: alone, commit: "c3", seed: 2 }),
      ], { dials: TEST_DIALS });
      expect(newRealTestFailuresOf(lone, [alone])).toEqual([1]);
    });

    it("judges a breakage by its own order after a crowd in another", () => {
      // The next day's order broke a crowd, and the day's order then
      // broke one test alone, which is that test's new real test failure.
      const crowd = crowdOf(TEST_DIALS.MASS_FAILURE_MIN_IDENTITIES);
      const alone = crowd[0]!;
      const at = (hour: number) =>
        `2026-08-20T${String(hour).padStart(2, "0")}:00:00.000Z`;
      const folded = foldObservations([
        ...crowd.map((test) =>
          saw("pass", { test, commit: "c0", seed: 1, startedAt: at(1) })
        ),
        ...crowd.map((test) =>
          saw("fail", { test, commit: "c0", seed: 2, startedAt: at(2) })
        ),
        saw("fail", { test: alone, commit: "c1", seed: 1, startedAt: at(3) }),
        saw("pass", { test: alone, commit: "c2", seed: 1, startedAt: at(4) }),
      ], { dials: TEST_DIALS });
      expect(newRealTestFailuresOf(folded, [alone])).toEqual([1]);
    });

    it("counts a crowd its order newly broke past a failure in another", () => {
      // One test was failing alone in the next day's order. The day's
      // order then broke it with a crowd, which credits none of them.
      const crowd = crowdOf(TEST_DIALS.MASS_FAILURE_MIN_IDENTITIES);
      const alone = crowd[0]!;
      const at = (hour: number) =>
        `2026-08-20T${String(hour).padStart(2, "0")}:00:00.000Z`;
      const folded = foldObservations([
        ...crowd.map((test) =>
          saw("pass", { test, commit: "c0", seed: 1, startedAt: at(0) })
        ),
        saw("fail", { test: alone, commit: "c1", seed: 2, startedAt: at(1) }),
        ...crowd.map((test) =>
          saw("fail", { test, commit: "c2", seed: 1, startedAt: at(2) })
        ),
        ...crowd.map((test) =>
          saw("pass", { test, commit: "c3", seed: 1, startedAt: at(3) })
        ),
      ], { dials: TEST_DIALS });
      expect(newRealTestFailuresOf(folded, crowd)).toEqual(crowd.map(() => 0));
    });

    it("keeps a crowd a crowd when the next day's order first sees it", () => {
      // The day's order broke a crowd, and its fix landed the next day,
      // after the next day's order had seen the same breakage.
      const crowd = crowdOf(TEST_DIALS.MASS_FAILURE_MIN_IDENTITIES);
      const at = (day: number, hour: number) =>
        `2026-08-${day}T${String(hour).padStart(2, "0")}:00:00.000Z`;
      const folded = foldObservations([
        ...crowd.map((test) =>
          saw("fail", { test, commit: "c1", seed: 1, startedAt: at(20, 1) })
        ),
        ...crowd.map((test) =>
          saw("fail", { test, commit: "c1", seed: 2, startedAt: at(20, 11) })
        ),
        ...crowd.map((test) =>
          saw("fail", {
            test,
            commit: "c2",
            seed: 2,
            day: "2026-08-21",
            startedAt: at(21, 1),
          })
        ),
        ...crowd.map((test) =>
          saw("pass", {
            test,
            commit: "c3",
            seed: 2,
            day: "2026-08-21",
            startedAt: at(21, 2),
          })
        ),
      ], { dials: TEST_DIALS });
      expect(newRealTestFailuresOf(folded, crowd)).toEqual(crowd.map(() => 0));
    });

    it("does not count what it was already failing", () => {
      // Red for a crowd already, and newly broken for one more test.
      const red = crowdOf(TEST_DIALS.MASS_FAILURE_MIN_IDENTITIES, "red");
      const fresh = crowdOf(1, "fresh");
      const folded = foldObservations([
        ...red.map((test) => saw("fail", { test, commit: "c1" })),
        ...[...red, ...fresh].map((test) =>
          saw("fail", { test, commit: "c2" })
        ),
        ...[...red, ...fresh].map((test) =>
          saw("pass", { test, commit: "c3" })
        ),
      ], { dials: TEST_DIALS });
      expect(newRealTestFailuresOf(folded, fresh)).toEqual([1]);
      expect(newRealTestFailuresOf(folded, red)).toEqual(red.map(() => 0));
    });
  });
});

describe("a skipped run", () => {
  it("counts as nothing at all", () => {
    const folded = foldObservations([
      saw("skip"),
      saw("skip", { commit: "c2" }),
    ], { dials: TEST_DIALS });
    const state = folded.get(KEY);
    expect(state?.runsByDay["2026-08-20"]).toBeUndefined();
    expect(state?.failuresByDay["2026-08-20"]).toBeUndefined();
  });

  it("does not show that a test failing on main was fixed", () => {
    // The default branch is still where the failure belongs, so the one
    // the pull request sees is not credited to the change in front of it.
    const folded = foldObservations([
      saw("fail", { commit: "c1" }),
      saw("skip", { commit: "c2" }),
      saw("fail", { commit: "c3", place: "pr", source: "branch" }),
    ], { dials: TEST_DIALS });
    expect(folded.get(KEY)?.prCatches).toBe(0);
  });
});

describe("how far back the fold remembers where a test passed", () => {
  /** A pass at each of `count` commits, one after another. */
  function passesAt(count: number): Observation[] {
    return Array.from({ length: count }, (_, i) =>
      saw("pass", {
        commit: `c${i}`,
        startedAt: `2026-08-20T${String(i).padStart(2, "0")}:00:00.000Z`,
      }));
  }

  it("reads a failure at a remembered commit as disagreement", () => {
    const context = emptyContext();
    foldObservations([saw("pass", { commit: "c0" })], {
      dials: TEST_DIALS,
      context,
    });
    const second = foldObservations([
      saw("pass", { commit: "c1", startedAt: "2026-08-20T01:00:00.000Z" }),
      saw("fail", { commit: "c0", startedAt: "2026-08-20T02:00:00.000Z" }),
    ], { dials: TEST_DIALS, context });
    const state = second.get(KEY)!;
    expect(state.flakesByDay["2026-08-20"]).toBe(1);
    expect(state.mainCatches).toBe(0);
  });

  it("keeps at most the reach, so the corpus times commits cannot grow", () => {
    // Every identity runs at nearly every commit, so an unbounded map is
    // the whole corpus multiplied by every commit it ever saw.
    const context = emptyContext();
    foldObservations(passesAt(TEST_DIALS.FLAKE_COMMIT_REACH + 6), {
      dials: TEST_DIALS,
      context,
    });
    expect(context.recentCommits.length).toBe(TEST_DIALS.FLAKE_COMMIT_REACH);
    expect(context.outcomesAtCommit.size).toBe(
      TEST_DIALS.FLAKE_COMMIT_REACH,
    );
  });

  it("forgets a clean test's pass once the commit falls out of reach", () => {
    const context = emptyContext();
    foldObservations(passesAt(TEST_DIALS.FLAKE_COMMIT_REACH + 2), {
      dials: TEST_DIALS,
      context,
    });
    // c0 is past the reach and the test has never failed, so nothing is
    // held against it and the late failure reads as a first failure.
    const late = foldObservations([
      saw("fail", { commit: "c0", startedAt: "2026-08-21T00:00:00.000Z" }),
    ], { dials: TEST_DIALS, context, prior: new Map() });
    expect(late.get(KEY)!.flakesByDay["2026-08-20"]).toBeUndefined();
  });

  it("keeps a failed test's passes past the reach", () => {
    // Once a test has failed it is a flake candidate, and its passes are
    // what a later disagreement is judged against, so they survive the
    // window that a clean test's do not.
    const context = emptyContext();
    foldObservations([
      saw("fail", { commit: "c0" }),
      saw("pass", { commit: "c0", startedAt: "2026-08-20T00:30:00.000Z" }),
    ], { dials: TEST_DIALS, context });
    foldObservations(
      passesAt(TEST_DIALS.FLAKE_COMMIT_REACH + 6).slice(1),
      { dials: TEST_DIALS, context },
    );
    const held = context.outcomesAtCommit.get("c0");
    expect(held).toBeDefined();
    expect([...held!.identities.get(KEY)!.keys()].sort()).toEqual([
      "fail",
      "pass",
    ]);
  });

  it("drops the window along with the days it aged out", () => {
    const context = emptyContext();
    foldObservations(passesAt(3), { dials: TEST_DIALS, context });
    expect(context.recentCommits.length).toBe(3);
    trimContext(context, "2027-01-01", TEST_DIALS);
    expect(context.outcomesAtCommit.size).toBe(0);
    expect(context.recentCommits).toEqual([]);
  });
});

describe("the two windows the context ages on", () => {
  it("keeps a failure the breadth rule can still reach", () => {
    // Breadth asks whether many branches saw one test fail around the
    // same time, and same-commit disagreement asks whether a rerun could
    // still arrive. One is weeks, the other hours, so a context aged on
    // a single span must be aged on the longer one and pay for it.
    const context = emptyContext();
    context.failures.set("k", [{ day: "2026-08-20", source: "a" }]);
    context.outcomesAtCommit.set("c1", {
      day: "2026-08-20",
      identities: new Map([["k", new Map([["pass", undefined]])]]),
    });
    const past = new Date(
      Date.parse("2026-08-20T00:00:00Z") +
        (TEST_DIALS.SAME_COMMIT_REACH_DAYS + 1) * 86_400_000,
    ).toISOString().slice(0, 10);
    trimContext(context, past, TEST_DIALS);
    expect(context.outcomesAtCommit.size).toBe(0);
    expect(context.failures.size).toBe(
      TEST_DIALS.NEW_REAL_TEST_FAILURE_BREADTH_WINDOW_DAYS >
          TEST_DIALS.SAME_COMMIT_REACH_DAYS
        ? 1
        : 0,
    );
  });
});

describe("a commit the window has already let go of", () => {
  const OTHER = { k: "unit", s: "memory", n: "another test" };
  const OTHER_KEY = testIdentityKey(OTHER);

  /** Passes at `count` commits after `c0`, one after another. */
  function moveOn(count: number): Observation[] {
    return Array.from({ length: count }, (_, i) =>
      saw("pass", {
        commit: `c${i + 1}`,
        startedAt: `2026-08-20T${String(i + 1).padStart(2, "0")}:00:00.000Z`,
      }));
  }

  it("remembers nothing new there about a test that has not failed", () => {
    // The commit is held only for the test that failed at it. Another
    // test arriving there later is not what it is being held for, and
    // remembering it would put the whole corpus back at that commit.
    const context = emptyContext();
    foldObservations([saw("fail", { commit: "c0" })], {
      dials: TEST_DIALS,
      context,
    });
    foldObservations(moveOn(TEST_DIALS.FLAKE_COMMIT_REACH + 1), {
      dials: TEST_DIALS,
      context,
    });

    const held = context.outcomesAtCommit.get("c0")!;
    expect([...held.identities.keys()]).toEqual([KEY]);
    foldObservations([
      saw("pass", {
        test: OTHER,
        commit: "c0",
        startedAt: "2026-08-20T20:00:00.000Z",
      }),
    ], { dials: TEST_DIALS, context });
    expect([...held.identities.keys()]).toEqual([KEY]);
    expect(held.identities.has(OTHER_KEY)).toBe(false);
  });

  it("lets go of a commit the window names but no longer holds", () => {
    // A stored window can name a commit whose outcomes did not survive
    // being read, so the walk that evicts has to tolerate one that is
    // already gone rather than assume the two agree.
    const context = parseContext({
      outcomesAtCommit: [],
      recentCommits: ["gone"],
      mainAtCommit: [],
      credited: [],
      failures: [],
    }, TEST_DIALS);
    expect(context.recentCommits).toEqual(["gone"]);
    foldObservations(moveOn(TEST_DIALS.FLAKE_COMMIT_REACH), {
      dials: TEST_DIALS,
      context,
    });
    expect(context.recentCommits).not.toContain("gone");
    expect(context.outcomesAtCommit.has("gone")).toBe(false);
  });
});

describe("a rerun that lands after the window would have let go", () => {
  it("still reads as the test disagreeing with itself", () => {
    // Aging happens once per batch and after it, so an entry past the
    // span survives until the next batch arrives. A pass and a failure
    // at one commit is disagreement however far apart they land, and
    // there is no change between them for a new real test failure to be
    // about, so the later answer is the better one and is left as it is.
    const context = emptyContext();
    const first = foldObservations([saw("pass", { commit: "c0" })], {
      dials: TEST_DIALS,
      context,
    });
    const late = foldObservations([
      saw("fail", {
        commit: "c0",
        day: "2026-08-30",
        startedAt: "2026-08-30T00:00:00.000Z",
      }),
    ], { dials: TEST_DIALS, context, prior: first });
    const state = late.get(KEY)!;
    expect(state.flakesByDay["2026-08-30"]).toBe(1);
    expect(state.mainCatches).toBe(0);
  });
});

describe("the day a new real test failure is dated to", () => {
  it("counts each new real test failure on its own day, beside the totals", () => {
    const state = stateFrom([
      saw("pass", { day: "2026-08-19", commit: "c0" }),
      saw("fail", { commit: "c1", place: "pr", source: "fix-writes" }),
      saw("fail", { commit: "c2", place: "pr", source: "tidy-up" }),
    ]);
    expect(state.newRealTestFailureDays).toEqual({
      "2026-08-20": {
        local: 0,
        pr: 2,
        main: 0,
        sources: ["fix-writes", "tidy-up"],
      },
    });
    expect(state.prCatches).toBe(2);
  });

  it("reads forward only the stored days it can count with, and totals those", () => {
    // What a stored aggregate holds is whatever its JSON says, so the
    // days are given as parsed JSON.
    const state = emptyState();
    state.newRealTestFailureDays = JSON.parse(`{
      "2026-08-18": { "local": 1, "pr": 2, "main": 0, "sources": ["fix"] },
      "2026-08-19": [1, 2, 0, []],
      "2026-08-20": null,
      "2026-08-21": { "local": -1, "pr": 0, "main": 0, "sources": [] },
      "someday": { "local": 0, "pr": 5, "main": 0, "sources": [] }
    }`);
    readNewRealTestFailuresForward(state);
    expect(state.newRealTestFailureDays).toEqual({
      "2026-08-18": { local: 1, pr: 2, main: 0, sources: ["fix"] },
    });
    expect([state.localCatches, state.prCatches, state.mainCatches])
      .toEqual([1, 2, 0]);
    expect(state.lastCatch).toBe("2026-08-18");
  });

  it("dates a new real test failure on main to the first failure the fix ended", () => {
    // One breakage, one new real test failure, dated to where the
    // breakage entered, which is the day a later reader divides the
    // history by.
    const state = stateFrom([
      saw("fail", { day: "2026-08-18", commit: "c0" }),
      saw("fail", { day: "2026-08-19", commit: "c1" }),
      saw("pass", { commit: "c2" }),
    ]);
    expect(Object.keys(state.newRealTestFailureDays)).toEqual(["2026-08-18"]);
    expect(state.newRealTestFailureDays["2026-08-18"]!.main).toBe(1);
  });
});

describe("moveHistory()", () => {
  /** A state holding something on each of two days. */
  function twoDays(): IdentityState {
    return {
      ...emptyState(),
      newRealTestFailureDays: {
        "2026-08-10": { local: 1, pr: 0, main: 0, sources: ["ianh"] },
        "2026-08-14": { local: 0, pr: 1, main: 0, sources: ["fix"] },
      },
      runsByDay: { "2026-08-10": 4, "2026-08-14": 5 },
      failuresByDay: { "2026-08-10": 1 },
      flakesByDay: { "2026-08-14": 1 },
      mainFailuresByDay: { "2026-08-10": 1, "2026-08-14": 2 },
      costByDay: {
        "2026-08-10": { ...samplesOf([40]), rule: COST_RULE },
        "2026-08-14": { ...samplesOf([50]), rule: COST_RULE },
      },
      pendingMain: [{ day: "2026-08-14", commit: "c9", source: "main" }],
      lastMainByOrder: [{ seed: 20260814, outcome: "fail" }],
    };
  }

  it("moves the days it is asked to and leaves the rest", () => {
    const from = twoDays();
    const into = emptyState();
    moveHistory(from, into, (day) => day < "2026-08-12");
    expect(Object.keys(into.newRealTestFailureDays)).toEqual(["2026-08-10"]);
    expect(into.runsByDay).toEqual({ "2026-08-10": 4 });
    expect(into.failuresByDay).toEqual({ "2026-08-10": 1 });
    expect(into.mainFailuresByDay).toEqual({ "2026-08-10": 1 });
    expect(from.mainFailuresByDay).toEqual({ "2026-08-14": 2 });
    expect(into.localCatches).toBe(1);
    expect(into.lastCatch).toBe("2026-08-10");
    expect(Object.keys(from.newRealTestFailureDays)).toEqual(["2026-08-14"]);
    expect(from.runsByDay).toEqual({ "2026-08-14": 5 });
    expect(from.pendingMain).toHaveLength(1);
    expect(from.localCatches).toBe(0);
    expect(from.prCatches).toBe(1);
    // Some of the history is still here, and so is what main last said.
    expect(from.lastMainByOrder).toEqual([{ seed: 20260814, outcome: "fail" }]);
    expect(into.lastMainByOrder).toBeUndefined();
  });

  it("adds a moved day to what the other state holds for it", () => {
    const into: IdentityState = {
      ...emptyState(),
      newRealTestFailureDays: {
        "2026-08-10": { local: 0, pr: 2, main: 0, sources: ["fix"] },
      },
      runsByDay: { "2026-08-10": 6 },
      costByDay: { "2026-08-10": { ...samplesOf([60]), rule: COST_RULE } },
    };
    moveHistory(twoDays(), into, () => true);
    expect(into.newRealTestFailureDays["2026-08-10"]).toEqual({
      local: 1,
      pr: 2,
      main: 0,
      sources: ["fix", "ianh"],
    });
    expect(into.runsByDay["2026-08-10"]).toBe(10);
    expect(into.costByDay["2026-08-10"]).toEqual({
      ...mergeSamples(samplesOf([60]), samplesOf([40])),
      rule: COST_RULE,
    });
    expect(into.localCatches + into.prCatches).toBe(4);
    expect(into.sources).toEqual(["fix", "ianh"]);
  });

  it("keeps the day it holds where the moved one was sealed by other rules", () => {
    const into: IdentityState = {
      ...emptyState(),
      costByDay: { "2026-08-10": { ...samplesOf([60]), rule: COST_RULE } },
    };
    const from = twoDays();
    from.costByDay["2026-08-10"] = { ...samplesOf([40]), rule: COST_RULE + 1 };
    moveHistory(from, into, () => true);
    expect(into.costByDay["2026-08-10"]).toEqual({
      ...samplesOf([60]),
      rule: COST_RULE,
    });
    expect(from.costByDay).toEqual({});
  });

  it("hands over what main last said once nothing is left behind", () => {
    const from = { ...twoDays(), ordersOnMain: ["2026-08-14"] };
    const into = emptyState();
    moveHistory(from, into, () => true);
    expect(into.lastMainByOrder).toEqual([{ seed: 20260814, outcome: "fail" }]);
    expect(from.lastMainByOrder).toBeUndefined();
    expect(into.pendingMain).toEqual([
      { day: "2026-08-14", commit: "c9", source: "main" },
    ]);
    expect(into.ordersOnMain).toEqual(["2026-08-14"]);
    expect(from.ordersOnMain).toBeUndefined();
  });
});

describe("renameInContext()", () => {
  const RENAMED = { k: "unit", s: "memory", n: "space > records a write" };
  const TO = testIdentityKey(RENAMED);

  /** What a fold remembers after a branch's failure at one commit. */
  function remembering() {
    const context = emptyContext();
    foldObservations([
      saw("fail", { day: "2026-08-10", place: "pr", source: "branch" }),
    ], { dials: TEST_DIALS, context, prior: holding() });
    return context;
  }

  /** The branch's failure seen again, under the new name. */
  function againAs(context: ReturnType<typeof emptyContext>) {
    return foldObservations([
      saw("fail", {
        test: RENAMED,
        day: "2026-08-10",
        place: "pr",
        source: "branch",
      }),
    ], { dials: TEST_DIALS, context, prior: holding([RENAMED]) }).get(TO)!;
  }

  it("carries what a fold remembers of a test to its new name", () => {
    // A record of a day before an alias's date resolves to the new
    // name, so a rerun of a commit the old name was credited at must
    // find that credit there.
    const renamed = remembering();
    renameInContext(renamed, (key) => key === KEY ? TO : key);
    expect(againAs(renamed).prCatches).toBe(0);
    expect(againAs(remembering()).prCatches).toBe(1);
  });

  it("adds a renamed test's failures to those its new name holds", () => {
    const context = emptyContext();
    context.failures.set(KEY, [{ day: "2026-08-10", source: "a" }]);
    context.failures.set(TO, [{ day: "2026-08-11", source: "b" }]);
    renameInContext(context, (key) => key === KEY ? TO : key);
    expect([...context.failures.keys()]).toEqual([TO]);
    expect(context.failures.get(TO)!.map((one) => one.source).sort())
      .toEqual(["a", "b"]);
  });

  it("merges a renamed test's entries with those its new name holds", () => {
    const context = emptyContext();
    context.outcomesAtCommit.set("c1#7", {
      day: "2026-08-10",
      identities: new Map([
        [KEY, new Map([["fail", undefined]])],
        [TO, new Map([["pass", undefined]])],
      ]),
    });
    // A failure at a point is the commit being broken there, whichever
    // name saw it, and a pass beside it does not clear that.
    context.mainAtCommit.set(`${KEY} c1#7`, {
      day: "2026-08-10",
      outcome: "fail",
    });
    context.mainAtCommit.set(`${TO} c1#7`, {
      day: "2026-08-11",
      outcome: "pass",
    });
    context.mainAtCommit.set(`${KEY} c2#7`, {
      day: "2026-08-10",
      outcome: "pass",
    });
    context.mainAtCommit.set(`${TO} c2#7`, {
      day: "2026-08-11",
      outcome: "fail",
    });
    context.credited.set(`${KEY} c1 a`, "2026-08-10");
    context.credited.set(`${TO} c1 a`, "2026-08-12");
    renameInContext(context, (key) => key === KEY ? TO : key);
    expect([...context.outcomesAtCommit.get("c1#7")!.identities]).toEqual([
      [TO, new Map([["pass", undefined], ["fail", undefined]])],
    ]);
    expect(context.mainAtCommit.get(`${TO} c1#7`)?.outcome).toBe("fail");
    expect(context.mainAtCommit.get(`${TO} c2#7`)?.outcome).toBe("fail");
    expect(context.mainAtCommit.size).toBe(2);
    // The earlier credit is the one a single fold would have kept.
    expect([...context.credited]).toEqual([[`${TO} c1 a`, "2026-08-10"]]);
  });

  it("renames by the day the context holds each entry against", () => {
    const context = emptyContext();
    context.failures.set(KEY, [
      { day: "2026-08-10", source: "a" },
      { day: "2026-08-16", source: "b" },
    ]);
    context.credited.set(`${KEY} c1 a`, "2026-08-10");
    context.credited.set(`${KEY} c2 b`, "2026-08-16");
    context.mainAtCommit.set(`${KEY} c1#7`, {
      day: "2026-08-10",
      outcome: "fail",
    });
    context.crowds.set("c1 a", {
      day: "2026-08-10",
      identities: new Set([KEY]),
    });
    renameInContext(
      context,
      (key, day) => key === KEY && day < "2026-08-15" ? TO : key,
    );
    expect(context.failures.get(TO)).toEqual([
      { day: "2026-08-10", source: "a" },
    ]);
    expect(context.failures.get(KEY)).toEqual([
      { day: "2026-08-16", source: "b" },
    ]);
    expect([...context.credited.keys()].sort()).toEqual(
      [`${KEY} c2 b`, `${TO} c1 a`].sort(),
    );
    expect([...context.mainAtCommit.keys()]).toEqual([`${TO} c1#7`]);
    expect([...context.crowds.get("c1 a")!.identities]).toEqual([TO]);
  });
});

describe("the failures on main a state keeps", () => {
  const JOB: CiJob = { runId: "11", runAttempt: 1, job: "Test (1/8)" };

  /** A failure on main on `day` at `commit`. */
  function failure(day: string, commit = "c1"): TestFailure {
    return { day, commit, failed: { place: "main" } };
  }

  it("names the commit, the order and the run of a failure on main", () => {
    const state = stateFrom([
      saw("fail", { commit: "c1", seed: 7, ci: JOB }),
      saw("pass", { commit: "c2", seed: 7, ci: JOB }),
    ]);
    expect(state.mainFailures).toEqual([{
      day: "2026-08-20",
      commit: "c1",
      seed: 7,
      failed: { place: "main", ci: JOB },
    }]);
  });

  it("keeps none for a pass, nor for a failure off main", () => {
    const state = stateFrom([
      saw("pass", { commit: "c1" }),
      saw("fail", { commit: "c2", place: "pr", source: "branch" }),
      saw("fail", { commit: "c3", place: "local", source: "someone" }),
    ]);
    expect(state.mainFailures).toBeUndefined();
  });

  it("keeps a failure that is also part of a disagreement", () => {
    const state = stateFrom([
      saw("fail", { commit: "c1", ci: JOB }),
      saw("pass", { commit: "c1", ci: { ...JOB, runAttempt: 2 } }),
    ]);
    expect(state.disagreements?.length).toBe(1);
    expect(state.mainFailures?.map((held) => held.commit)).toEqual(["c1"]);
  });

  it("keeps a failure continuing one at an earlier commit", () => {
    const state = stateFrom([
      saw("fail", { commit: "c1", day: "2026-08-19" }),
      saw("fail", { commit: "c2", day: "2026-08-20" }),
    ]);
    expect(state.mainFailures).toEqual([
      failure("2026-08-19", "c1"),
      failure("2026-08-20", "c2"),
    ]);
  });

  it("keeps a failure that many branches share", () => {
    // A flaky test fails wherever it runs, which is how a broken environment
    // looks as well.
    const state = stateFrom([
      ...["a", "b", "c", "d", "e", "f"].map((source) =>
        saw("fail", { commit: source, place: "pr", source })
      ),
      saw("fail", { commit: "c1" }),
    ]);
    expect(state.mainFailures?.map((held) => held.commit)).toEqual(["c1"]);
  });

  it("keeps none from a run that failed a crowd of tests", () => {
    const crowd = (commit: string, size: number) =>
      Array.from(
        { length: size },
        (_, at) =>
          saw("fail", {
            commit,
            test: { ...TEST, n: `test ${at}` },
          }),
      );
    const few = TEST_DIALS.MASS_FAILURE_MIN_IDENTITIES - 1;
    const states = foldObservations([
      ...crowd("small", few),
      ...crowd("large", few + 1),
    ], { dials: TEST_DIALS });
    for (const state of states.values()) {
      expect((state.mainFailures ?? []).map((held) => held.commit)).not
        .toContain("large");
    }
    expect(
      [...states.values()].filter((state) => state.mainFailures !== undefined)
        .length,
    ).toBe(few);
  });

  it("keeps none from a run whose crowd arrives over several batches", () => {
    // All of them were failing already, so the second run breaks none newly.
    const size = TEST_DIALS.MASS_FAILURE_MIN_IDENTITIES + 10;
    const batch = (commit: string, from: number, to: number) =>
      Array.from(
        { length: to - from },
        (_, at) =>
          saw("fail", { commit, test: { ...TEST, n: `test ${from + at}` } }),
      );
    const fold = (...pieces: Observation[][]) => {
      const context = emptyContext();
      let states = new Map<string, IdentityState>();
      for (const piece of pieces) {
        states = foldObservations(piece, {
          dials: TEST_DIALS,
          context,
          prior: states,
        });
      }
      return new Set(
        [...states.values()].flatMap((state) =>
          (state.mainFailures ?? []).map((held) => held.commit)
        ),
      );
    };
    const few = TEST_DIALS.MASS_FAILURE_MIN_IDENTITIES - 1;
    const earlier = batch("c1", 0, few);
    expect(fold(
      earlier,
      batch("c2", 0, few),
      batch("c2", few, size - 5),
      batch("c2", size - 5, size),
    )).toEqual(new Set(["c1"]));
    expect(fold(earlier, batch("c2", 0, few))).toEqual(new Set(["c1", "c2"]));
  });

  it("keeps the newest ten, oldest first", () => {
    const day = (at: number) => `2026-08-${String(at).padStart(2, "0")}`;
    const state = stateFrom(
      Array.from(
        { length: 12 },
        (_, at) => saw("fail", { day: day(at + 1), commit: `c${at}` }),
      ),
    );
    expect(state.mainFailures?.map((held) => held.day)).toEqual(
      Array.from({ length: 10 }, (_, at) => day(at + 3)),
    );
  });

  it("ages them over the flake window", () => {
    const state = emptyState();
    state.mainFailures = [failure("2026-06-01"), failure("2026-08-01")];
    trimWindows(state, "2026-08-20", TEST_DIALS);
    expect(state.mainFailures).toEqual([failure("2026-08-01")]);
    trimWindows(state, "2026-12-01", TEST_DIALS);
    expect(state.mainFailures).toBeUndefined();
  });

  it("moves those of the days that move, and keeps the rest", () => {
    const from = emptyState();
    const into = emptyState();
    from.mainFailures = [
      failure("2026-08-01", "a"),
      failure("2026-08-10", "b"),
    ];
    into.mainFailures = [failure("2026-08-05", "c")];
    expect(daysHeld(from)).toEqual(new Set(["2026-08-01", "2026-08-10"]));
    moveHistory(from, into, (day) => day < "2026-08-05");
    expect(from.mainFailures).toEqual([failure("2026-08-10", "b")]);
    expect(into.mainFailures).toEqual([
      failure("2026-08-01", "a"),
      failure("2026-08-05", "c"),
    ]);
  });

  it("reads forward only those a stored state holds that read as one", () => {
    const state = emptyState();
    Object.assign(state, {
      mainFailures: [
        failure("2026-08-01"),
        { ...failure("2026-08-02"), failed: { place: "elsewhere" } },
        "not one",
      ],
    });
    readFailuresForward(state);
    expect(state.mainFailures).toEqual([failure("2026-08-01")]);
    Object.assign(state, { mainFailures: "not a list" });
    readFailuresForward(state);
    expect(state.mainFailures).toBeUndefined();
  });
});

describe("the disagreements a state keeps", () => {
  /** The job of attempt `attempt` of workflow run `run`. */
  function job(run: string, attempt = 1): CiJob {
    return { runId: run, runAttempt: attempt, job: "Test (1/8)" };
  }

  /** A disagreement on `day` at `commit`, failing on a workstation. */
  function local(day: string, commit = "c1"): Disagreement {
    return { day, commit, failed: { place: "local" } };
  }

  it("names the failing and the passing run of a disagreement in one batch", () => {
    const failed = job("11", 1);
    const passed = job("11", 2);
    const state = stateFrom([
      saw("fail", { commit: "c1", seed: 7, place: "pr", ci: failed }),
      saw("pass", { commit: "c1", seed: 7, place: "pr", ci: passed }),
    ]);
    expect(state.flakesByDay["2026-08-20"]).toBe(1);
    expect(state.disagreements).toEqual([{
      day: "2026-08-20",
      commit: "c1",
      seed: 7,
      failed: { place: "pr", ci: failed },
      passed: { place: "pr", ci: passed },
    }]);
  });

  it("keeps none for a failure that nothing at its commit passed", () => {
    const state = stateFrom([
      saw("pass", { commit: "c1", place: "pr", ci: job("11") }),
      saw("fail", { commit: "c2", place: "pr", ci: job("12") }),
    ]);
    expect(state.flakesByDay).toEqual({});
    expect(state.disagreements).toBeUndefined();
  });

  it("names a pass an earlier batch saw, through the stored context", () => {
    // The context travels between publisher runs as JSON, so the run it
    // remembers has to survive that as well.
    const context = emptyContext();
    const first = foldObservations([
      saw("pass", { commit: "c1", place: "pr", ci: job("21") }),
    ], { dials: TEST_DIALS, context, prior: holding() });
    const stored = parseContext(
      JSON.parse(JSON.stringify(serializeContext(context))),
      TEST_DIALS,
    );
    const second = foldObservations([
      saw("fail", { commit: "c1", place: "pr", ci: job("22") }),
    ], { dials: TEST_DIALS, context: stored, prior: first });
    expect(second.get(KEY)!.disagreements).toEqual([{
      day: "2026-08-20",
      commit: "c1",
      failed: { place: "pr", ci: job("22") },
      passed: { place: "pr", ci: job("21") },
    }]);
  });

  it("names the runs of a failure on main that a later batch's pass judges", () => {
    const context = emptyContext();
    const first = foldObservations([
      saw("fail", { commit: "c1", ci: job("31") }),
    ], { dials: TEST_DIALS, context });
    const second = foldObservations([
      saw("pass", { commit: "c1", ci: job("31", 2) }),
    ], { dials: TEST_DIALS, context, prior: first });
    expect(second.get(KEY)!.disagreements).toEqual([{
      day: "2026-08-20",
      commit: "c1",
      failed: { place: "main", ci: job("31") },
      passed: { place: "main", ci: job("31", 2) },
    }]);
  });

  it("keeps once a job's repeated failures beside one pass, and counts each", () => {
    const state = stateFrom([
      saw("fail", { commit: "c1", place: "pr", ci: job("41") }),
      saw("pass", { commit: "c1", place: "pr", ci: job("41") }),
      saw("fail", { commit: "c1", place: "pr", ci: job("41") }),
      saw("fail", { commit: "c1", place: "pr", ci: job("41", 2) }),
    ]);
    expect(state.flakesByDay["2026-08-20"]).toBe(3);
    expect(state.disagreements!.map((held) => held.failed.ci)).toEqual([
      job("41"),
      job("41", 2),
    ]);
  });

  it("keeps the newest ten, oldest first", () => {
    const observations = Array.from({ length: 12 }, (_, at) => {
      const day = `2026-08-${String(at + 1).padStart(2, "0")}`;
      return [
        saw("pass", { day, commit: `c${at}`, place: "pr", ci: job(`${at}`) }),
        saw("fail", { day, commit: `c${at}`, place: "pr", ci: job(`${at}`) }),
      ];
    }).flat();
    const state = stateFrom(observations);
    expect(Object.values(state.flakesByDay).length).toBe(12);
    expect(state.disagreements!.map((held) => held.day)).toEqual(
      Array.from(
        { length: 10 },
        (_, at) => `2026-08-${String(at + 3).padStart(2, "0")}`,
      ),
    );
  });

  it("ages them over the flake window", () => {
    const state = emptyState();
    state.disagreements = [local("2026-06-01"), local("2026-08-01")];
    trimWindows(state, "2026-08-20", TEST_DIALS);
    expect(state.disagreements).toEqual([local("2026-08-01")]);
    trimWindows(state, "2026-12-01", TEST_DIALS);
    expect(state.disagreements).toBeUndefined();
  });

  it("moves those of the days that move, and keeps the rest", () => {
    const from = emptyState();
    const into = emptyState();
    from.disagreements = [local("2026-08-01", "a"), local("2026-08-10", "b")];
    into.disagreements = [local("2026-08-05", "c")];
    moveHistory(from, into, (day) => day < "2026-08-05");
    expect(from.disagreements).toEqual([local("2026-08-10", "b")]);
    expect(into.disagreements).toEqual([
      local("2026-08-01", "a"),
      local("2026-08-05", "c"),
    ]);
  });

  it("reads forward only those a stored state holds that read as one", () => {
    const state = emptyState();
    Object.assign(state, {
      disagreements: [
        local("2026-08-01"),
        { day: "2026-02-31", commit: "c1", failed: { place: "local" } },
        { day: "2026-08-02", commit: "c1", failed: { place: "elsewhere" } },
        "not one",
      ],
    });
    readFailuresForward(state);
    expect(state.disagreements).toEqual([local("2026-08-01")]);
    Object.assign(state, { disagreements: "not a list" });
    readFailuresForward(state);
    expect(state.disagreements).toBeUndefined();
  });

  it("reads forward only the jobs a stored pending failure names that read as one", () => {
    // Each becomes the failing run of a disagreement once a pass judges it.
    const state = emptyState();
    const pending = { day: "2026-08-20", commit: "c1", source: "main" };
    state.pendingMain = [
      { ...pending, ci: job("51") },
      { ...pending, ci: { ...job("52"), runAttempt: 0 } },
    ];
    readFailuresForward(state);
    expect(state.pendingMain).toEqual([{ ...pending, ci: job("51") }, pending]);
  });

  it("reads a stored context naming no runs as one whose runs are unknown", () => {
    const back = parseContext({
      outcomesAtCommit: [["c1", {
        day: "2026-08-20",
        identities: [[KEY, ["pass", "fail"]], ["k", ["pass"], [5]]],
        runs: [{ place: "nowhere" }],
      }]],
    }, TEST_DIALS);
    const seen = back.outcomesAtCommit.get("c1")!.identities;
    expect([...seen.get(KEY)!]).toEqual([
      ["pass", undefined],
      ["fail", undefined],
    ]);
    expect([...seen.get("k")!]).toEqual([["pass", undefined]]);
    // Written again, an unknown run stays unknown rather than taking
    // another outcome's.
    const again = parseContext(serializeContext(back), TEST_DIALS);
    expect([...again.outcomesAtCommit.get("c1")!.identities.get(KEY)!])
      .toEqual([["pass", undefined], ["fail", undefined]]);
  });
});

describe("whether a failure off `main` is one `main` already had", () => {
  /** Which of the pull requests' failures `observations` mark as `main`'s. */
  function marked(observations: readonly Observation[]) {
    const context = emptyContext();
    foldObservations(observations, {
      dials: TEST_DIALS,
      prior: holding(),
      context,
    });
    return context.failures.get(KEY)!
      .filter(({ source }) => source !== "main")
      .map(({ brokenOnMain }) => brokenOnMain === true);
  }
  const onChange = saw("fail", { source: "fix", place: "pr" });

  it("says so where `main` failed at the commit, whether or not it passed there too", () => {
    expect(marked([saw("fail"), saw("pass"), onChange])).toEqual([true]);
    expect(marked([saw("pass"), saw("fail"), onChange])).toEqual([true]);
    expect(marked([saw("pass"), onChange])).toEqual([false]);
  });

  it("asks what `main` said at the commit before what it last said", () => {
    const broken = saw("fail", { commit: "c2" });
    const fixed = saw("pass", { commit: "c2" });
    expect(marked([saw("pass"), broken, onChange])).toEqual([false]);
    expect(marked([saw("fail"), fixed, onChange])).toEqual([true]);
    // It said nothing at this one.
    const elsewhere = { ...onChange, commit: "c3" };
    expect(marked([saw("pass"), broken, elsewhere])).toEqual([true]);
    expect(marked([saw("fail"), fixed, elsewhere])).toEqual([false]);
  });
});
