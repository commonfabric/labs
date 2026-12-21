import { expect } from "@std/expect";
import { FakeTime } from "@std/testing/time";
import { FrameReader } from "@commonfabric/github-webhooks/relay";
import { afterEach, beforeEach, describe, it } from "@commonfabric/test-support/test";
import type { ControllerReport } from "../runner-board.ts";
import {
  CONTROLLER_QUIET_MS,
  dashboardRunnerController,
  MAX_REPORT_BYTES,
  OBSERVER_QUIET_MS,
  readReport,
  RunnerController,
} from "../runner-controller.ts";
import type { ControllerRecord } from "../runner-controller.ts";
import { controllerReport, encodeReport, FakeController } from "./runner-controller.ts";

/** When each case starts the clock. */
const NOW = Date.UTC(2026, 11, 16, 4);

/** A report of a pass that succeeded with every number given. */
const FULL = {
  atMs: NOW - 1_000,
  busy: 270,
  idle: 3,
  booting: 27,
  queued: 54,
  queuedCount: 50,
  handoff: 4,
  targetBefore: 290,
  targetAfter: 300,
  grown: 10,
  oldestQueuedSeconds: 600,
  githubRateRemaining: 13_286,
  passMs: 840,
  idlePool: 2,
  need: 330,
  have: 300,
  rogueRunnerCount: 1,
  pending: 5,
  reason: ["webhook:queued"],
  deleted: ["vm-1", "vm-2"],
  trimmed: ["vm-3"],
  errors: ["a note"],
  idleVms: ["vm-4", "vm-5"],
  bootingVms: ["vm-6"],
  otherVms: ["vm-7"],
};

/** What the controller's own encoder writes for `FULL`. */
const CONTROLLER_BYTES = [
  2, 0, 2, 0, 76, 0, 0, 1, 162, 125, 1, 202, 24, 0, 0, 1, 14, 0, 0, 0, 3, 0, 0, 0, 27, 0, 0, 0, 54, 0, 0, 0, 50,
  0, 0, 0, 4, 0, 0, 1, 34, 0, 0, 1, 44, 0, 0, 0, 10, 0, 0, 2, 88, 0, 0, 51, 230, 0, 0, 3, 72, 0, 0, 0, 2, 0, 0,
  1, 74, 0, 0, 1, 44, 0, 0, 0, 1, 0, 0, 0, 5, 7, 0, 1, 0, 14, 119, 101, 98, 104, 111, 111, 107, 58, 113, 117, 101,
  117, 101, 100, 0, 2, 0, 4, 118, 109, 45, 49, 0, 4, 118, 109, 45, 50, 0, 1, 0, 4, 118, 109, 45, 51, 0, 1, 0, 6,
  97, 32, 110, 111, 116, 101, 0, 2, 0, 4, 118, 109, 45, 52, 0, 4, 118, 109, 45, 53, 0, 1, 0, 4, 118, 109, 45, 54,
  0, 1, 0, 4, 118, 109, 45, 55,
];

/**
 * What the controller's own encoder writes for `FULL` as a VM deleted since
 * the pass: of kind 4, naming only that VM as deleted, and none as trimmed.
 */
const CONTROLLER_RESTATED_BYTES = [
  4, 0, 2, 0, 76, 0, 0, 1, 162, 125, 1, 202, 24, 0, 0, 1, 14, 0, 0, 0, 3, 0, 0, 0, 27, 0, 0, 0, 54, 0, 0, 0, 50,
  0, 0, 0, 4, 0, 0, 1, 34, 0, 0, 1, 44, 0, 0, 0, 10, 0, 0, 2, 88, 0, 0, 51, 230, 0, 0, 3, 72, 0, 0, 0, 2, 0, 0,
  1, 74, 0, 0, 1, 44, 0, 0, 0, 1, 0, 0, 0, 5, 7, 0, 1, 0, 14, 119, 101, 98, 104, 111, 111, 107, 58, 113, 117, 101,
  117, 101, 100, 0, 1, 0, 4, 118, 109, 45, 56, 0, 0, 0, 1, 0, 6, 97, 32, 110, 111, 116, 101, 0, 2, 0, 4, 118, 109,
  45, 52, 0, 4, 118, 109, 45, 53, 0, 1, 0, 4, 118, 109, 45, 54, 0, 1, 0, 4, 118, 109, 45, 55,
];

/**
 * Returns when each of `names` entered its list, as the first pass the
 * dashboard reads says: no later than its pass ended, `at`.
 */
function enteredBy(at: number, ...names: string[]): ControllerReport["entered"] {
  return Object.fromEntries(names.map((name) => [name, { at, earlier: true }]));
}

/** The report the dashboard reads from `FULL`. */
const FULL_REPORT: ControllerReport = {
  at: NOW - 1_000,
  failure: null,
  observing: false,
  relay: true,
  idleVms: ["vm-4", "vm-5"],
  bootingVms: ["vm-6"],
  otherVms: ["vm-7"],
  entered: {},
  // Those the instance group had yet to make, and those grown.
  requested: 5 + 10,
  rogue: 1,
  requestsLeft: 13_286,
  notes: ["a note"],
};

/**
 * `FULL_REPORT` as the dashboard holds it when it is the first pass it reads,
 * with when each VM entered its list.
 */
const HELD: ControllerReport = { ...FULL_REPORT, entered: enteredBy(NOW - 1_000, "vm-4", "vm-5", "vm-6", "vm-7") };

/** A report in which every number is unknown, and every list empty. */
const UNKNOWN = controllerReport({ idleVms: [], bootingVms: [], otherVms: [] });

/** Returns what reading `bytes` one report at a time yields, until it ends. */
async function records(bytes: Uint8Array): Promise<(ControllerRecord | null)[]> {
  const frames = new FrameReader(ReadableStream.from([bytes]));
  const read: (ControllerRecord | null)[] = [];
  for (;;) {
    const record = await readReport(frames);
    if (record === undefined) return read;
    read.push(record);
  }
}

/** Returns the reports that reading `bytes` yields, without their kinds. */
async function reports(bytes: Uint8Array): Promise<(ControllerReport | null)[]> {
  return (await records(bytes)).map((record) => record?.report ?? null);
}

/** Returns `parts` one after another. */
function joined(...parts: Uint8Array[]): Uint8Array {
  const bytes = new Uint8Array(parts.reduce((sum, part) => sum + part.length, 0));
  let at = 0;
  for (const part of parts) {
    bytes.set(part, at);
    at += part.length;
  }
  return bytes;
}

describe("runner-controller", () => {
  let time: FakeTime;
  let errors: string[];
  const realError = console.error;

  beforeEach(() => {
    time = new FakeTime(NOW);
    errors = [];
    console.error = (...args: unknown[]) => {
      errors.push(args.map(String).join(" "));
    };
  });

  afterEach(() => {
    time.restore();
    console.error = realError;
  });

  describe("readReport()", () => {
    it("returns what a pass that succeeded reported, by the dashboard's names", async () => {
      expect(await records(encodeReport(FULL))).toEqual([{ kind: "pass", report: FULL_REPORT }]);
    });

    it("reads what the controller's own encoder writes", async () => {
      // `encodeStatus()` in `tofu/ci-runners/controller/src/status.js` in the
      // infra repository wrote these bytes for `FULL`.
      const written = new Uint8Array(CONTROLLER_BYTES);

      expect(encodeReport(FULL)).toEqual(written);
      expect(await reports(written)).toEqual([FULL_REPORT]);
    });

    it("returns the snapshot a new connection opens with as a pass that succeeded", async () => {
      expect(await records(encodeReport({ ...FULL, kind: 1 }))).toEqual([{ kind: "restated", report: FULL_REPORT }]);
    });

    it("returns why a pass failed, with no notes", async () => {
      const failed = encodeReport({ kind: 3, atMs: NOW, errors: ["reclaim runners: reconcile(timer) exceeded 90000 ms"] });

      expect(await reports(failed)).toEqual([{
        ...UNKNOWN,
        at: NOW,
        failure: "reclaim runners: reconcile(timer) exceeded 90000 ms",
      }]);
    });

    it("returns a failure that gives no reason as a failure all the same", async () => {
      const [report] = await reports(encodeReport({ kind: 3 }));

      expect(report?.failure).toBe("failed, with no reason given");
    });

    it("reads what the controller's own encoder writes for a VM deleted since the pass, as that pass restated", async () => {
      // `encodeStatus()` in the infra repository wrote these bytes.
      const written = new Uint8Array(CONTROLLER_RESTATED_BYTES);

      expect(encodeReport({ ...FULL, kind: 4, deleted: ["vm-8"], trimmed: [] })).toEqual(written);
      expect(await records(written)).toEqual([{ kind: "restated", report: FULL_REPORT }]);
    });

    it("returns `null` for a report of a kind it does not know, and reads the report after it", async () => {
      expect(await reports(joined(encodeReport({ ...FULL, kind: 255 }), encodeReport(FULL))))
        .toEqual([null, FULL_REPORT]);
    });

    it("reads the controller's role and the state of its relay, a value it does not know as neither", async () => {
      const read = await reports(joined(
        encodeReport({ role: 1, relay: 1 }),
        encodeReport({ role: 0, relay: 0 }),
        encodeReport({ role: 7, relay: 7 }),
      ));

      expect(read.map((report) => [report?.observing, report?.relay])).toEqual([
        [true, false],
        [false, null],
        [false, null],
      ]);
    });

    it("returns every number written as all ones as unknown", async () => {
      expect(await reports(encodeReport())).toEqual([UNKNOWN]);
    });

    it("returns as unknown every number a fixed section cut short does not wholly hold", async () => {
      // Ten bytes hold the time and half of the first number.
      const read = await reports(joined(
        encodeReport(FULL, { fixed: 10 }),
        encodeReport(FULL, { fixed: 0 }),
        encodeReport(FULL, { fixed: 8 + 4 * 8 }),
      ));

      const lists = { idleVms: ["vm-4", "vm-5"], bootingVms: ["vm-6"], otherVms: ["vm-7"], notes: ["a note"] };
      expect(read).toEqual([
        { ...UNKNOWN, ...lists, at: NOW - 1_000 },
        { ...UNKNOWN, ...lists },
        // Eight numbers hold no count of the VMs the controller has, so no
        // count of those requested.
        { ...UNKNOWN, ...lists, at: NOW - 1_000 },
      ]);
    });

    it("returns no names of VMs from a controller that does not write them", async () => {
      expect(await reports(encodeReport(FULL, { lists: 4 }))).toEqual([
        { ...FULL_REPORT, idleVms: null, bootingVms: null, otherVms: null },
      ]);
    });

    it("returns no names of other VMs from a controller that names only those idle and booting", async () => {
      expect(await reports(encodeReport(FULL, { lists: 6 }))).toEqual([{ ...FULL_REPORT, otherVms: null }]);
    });

    it("works out the VMs requested from those it counts when the controller does not say how many its group had yet to make", async () => {
      const read = await reports(joined(
        encodeReport({ ...FULL, pending: undefined }),
        // More than it asked for, as when its counts are of different moments.
        encodeReport({ ...FULL, pending: undefined, busy: 290 }),
      ));

      // `have`, less those busy, idle and booting, and with those grown.
      expect(read.map((report) => report?.requested)).toEqual([300 - 270 - 3 - 27 + 10, 0]);
    });

    it("skips the numbers and lists it does not know, and reads the report after them", async () => {
      const longer = encodeReport(FULL, { fixed: 8 + 4 * 17 + 6, extra: [["more"], []] });

      expect(await reports(joined(longer, encodeReport()))).toEqual([FULL_REPORT, UNKNOWN]);
    });

    it("throws for a report longer than `MAX_REPORT_BYTES`, which shows that the stream is not the controller's", async () => {
      const strings = Array.from({ length: Math.ceil(MAX_REPORT_BYTES / 0xffff) }, () => "x".repeat(0xffff));

      await expect(reports(encodeReport({ errors: strings }))).rejects.toThrow(
        `a report of more than ${MAX_REPORT_BYTES} bytes is longer than the controller writes`,
      );
      expect(await reports(encodeReport({ errors: strings.slice(2) }))).toHaveLength(1);
    });

    it("returns `undefined` when the stream ends partway through a report", async () => {
      const whole = encodeReport(FULL);
      const counted = 5 + ((whole[3] << 8) | whole[4]) + 1;

      // Lengths that end in the head, in the fixed section, just after the
      // count of lists, inside a list's count, and inside the last string.
      for (const length of [0, 3, 5, 40, counted, counted + 1, whole.length - 1]) {
        expect(await reports(whole.subarray(0, length))).toEqual([]);
      }
    });
  });

  describe("RunnerController", () => {
    describe("constructor()", () => {
      it("follows no controller when given no way to connect", async () => {
        const controller = new RunnerController();

        await controller.connect();
        expect(controller.state).toBeNull();
      });
    });

    describe("instance members", () => {
      describe("state", () => {
        it("says the dashboard is not connected to the controller before it reports, even with a connection open", async () => {
          const fake = new FakeController();

          expect(fake.controller.state).toEqual({ connected: false, latest: null, pass: null });
          await fake.controller.connect();
          expect(fake.controller.state).toEqual({ connected: false, latest: null, pass: null });
        });

        it("holds the latest report", async () => {
          const fake = new FakeController();
          await fake.controller.connect();

          await fake.report(FULL);

          expect(fake.controller.state).toEqual({ connected: true, latest: HELD, pass: HELD });
        });

        it("holds a failure that follows a pass", async () => {
          const fake = new FakeController();
          await fake.controller.connect();
          await fake.report(FULL);

          await fake.report({ kind: 3, errors: ["list runners: timed out"] });

          expect(fake.controller.state).toEqual({
            connected: true,
            latest: { ...UNKNOWN, at: NOW, failure: "list runners: timed out" },
            pass: HELD,
          });
        });

        it("holds a VM deleted since the pass as gone from that pass, which stays as recent as it was", async () => {
          const fake = new FakeController();
          await fake.controller.connect();
          await fake.report({ ...FULL, otherVms: ["vm-7", "vm-8"] });

          await fake.report({ ...FULL, kind: 4 });

          expect(fake.controller.state).toEqual({ connected: true, latest: HELD, pass: HELD });
          time.tick(CONTROLLER_QUIET_MS - 1_001);
          expect(fake.controller.state?.pass).toEqual(HELD);
          time.tick(1);
          expect(fake.controller.state).toEqual({ connected: false, latest: HELD, pass: null });
        });

        it("ignores a restatement of a pass older than the one held", async () => {
          const fake = new FakeController();
          await fake.controller.connect();
          await fake.report(FULL);

          await fake.write(joined(encodeReport({ ...FULL, kind: 4, atMs: NOW - 5_000, otherVms: [] }), encodeReport({ kind: 3, errors: ["y"] })));

          expect([fake.controller.state?.pass, fake.controller.state?.latest?.failure]).toEqual([HELD, "y"]);
        });

        it("keeps a failure as the latest report when a VM is deleted after it, until a pass succeeds", async () => {
          const fake = new FakeController();
          await fake.controller.connect();
          await fake.report({ ...FULL, otherVms: ["vm-7", "vm-8"] });
          const failure = { ...UNKNOWN, at: NOW, failure: "list runners: timed out" };
          await fake.report({ kind: 3, errors: ["list runners: timed out"] });

          await fake.report({ ...FULL, kind: 4 });

          expect(fake.controller.state).toEqual({ connected: true, latest: failure, pass: HELD });
          await fake.report({ ...FULL, atMs: NOW + 1, otherVms: [] });
          // The VMs that stay in their lists entered them as the first pass said.
          const next = { ...HELD, at: NOW + 1, otherVms: [], entered: enteredBy(NOW - 1_000, "vm-4", "vm-5", "vm-6") };
          expect(fake.controller.state).toEqual({ connected: true, latest: next, pass: next });
        });

        it("says when each VM entered its list, and whether it may have been there before the connection's first pass", async () => {
          const fake = new FakeController();
          await fake.controller.connect();
          await fake.report({ atMs: NOW - 2_000, idleVms: ["a"], bootingVms: ["b"], otherVms: ["c"] });

          await fake.report({ atMs: NOW - 1_000, idleVms: ["a", "b"], bootingVms: ["d"], otherVms: [] });
          await fake.report({ kind: 3, errors: ["list runners: timed out"] });

          expect(fake.controller.state?.pass?.entered).toEqual({
            a: { at: NOW - 2_000, earlier: true },
            b: { at: NOW - 1_000, earlier: false },
            d: { at: NOW - 1_000, earlier: false },
          });
          // A VM may have left its list and come back while the dashboard was
          // away, and anything may have changed at any time since the pass it
          // last read.
          await fake.end();
          await fake.controller.connect();
          await fake.report({ kind: 1, atMs: NOW, idleVms: ["a"], bootingVms: [], otherVms: ["b", "e"] });
          expect(fake.controller.state?.pass?.entered).toEqual({
            a: { at: NOW, earlier: true },
            b: { at: NOW, earlier: true },
            e: { at: NOW, earlier: true },
          });
          await fake.report({ atMs: NOW + 1_000, idleVms: ["a", "e"], bootingVms: [], otherVms: ["b"] });
          expect(fake.controller.state?.pass?.entered).toEqual({
            a: { at: NOW, earlier: true },
            b: { at: NOW, earlier: true },
            e: { at: NOW + 1_000, earlier: false },
          });
        });

        it("keeps when each VM entered its list over a new connection that opens with the pass held", async () => {
          const fake = new FakeController();
          await fake.controller.connect();
          await fake.report({ atMs: NOW - 2_000, idleVms: [], bootingVms: ["a"], otherVms: [] });
          await fake.report({ atMs: NOW - 1_000, idleVms: ["a"], bootingVms: [], otherVms: [] });
          await fake.end();
          await fake.controller.connect();

          await fake.report({ kind: 1, atMs: NOW - 1_000, idleVms: ["a"], bootingVms: [], otherVms: [] });

          expect(fake.controller.state?.pass?.entered).toEqual({ a: { at: NOW - 1_000, earlier: false } });
        });

        it("says a VM may have been in its list before a pass when the pass before it did not give every list", async () => {
          const fake = new FakeController();
          await fake.controller.connect();
          await fake.write(encodeReport({ atMs: NOW - 1_000, idleVms: ["a"], bootingVms: [] }, { lists: 6 }));

          await fake.report({ atMs: NOW, idleVms: ["a"], bootingVms: [], otherVms: ["b"] });

          expect(fake.controller.state?.pass?.entered).toEqual({
            a: { at: NOW - 1_000, earlier: true },
            b: { at: NOW, earlier: true },
          });
        });

        it("says a VM may have been in its list before a pass when the pass before it listed it there but gave no time", async () => {
          const fake = new FakeController();
          await fake.controller.connect();
          await fake.write(encodeReport({ idleVms: ["a"], bootingVms: [], otherVms: [] }));
          expect(fake.controller.state?.latest?.entered).toEqual({});

          await fake.report({ atMs: NOW, idleVms: ["a"], bootingVms: ["b"], otherVms: [] });

          expect(fake.controller.state?.pass?.entered).toEqual({
            a: { at: NOW, earlier: true },
            b: { at: NOW, earlier: false },
          });
        });

        it("ends a failure held when a new connection opens with a pass that succeeded since", async () => {
          const fake = new FakeController();
          await fake.controller.connect();
          await fake.report(FULL);
          await fake.report({ kind: 3, errors: ["list runners: timed out"] });
          await fake.end();
          await fake.controller.connect();

          await fake.report({ ...FULL, kind: 1, atMs: NOW + 1 });

          const since = { ...HELD, at: NOW + 1, entered: enteredBy(NOW + 1, "vm-4", "vm-5", "vm-6", "vm-7") };
          expect(fake.controller.state).toEqual({ connected: true, latest: since, pass: since });
        });

        it("takes the VMs deleted while it was away from the pass a new connection opens with, keeping a failure since", async () => {
          const fake = new FakeController();
          await fake.controller.connect();
          await fake.report({ ...FULL, otherVms: ["vm-7", "vm-8"] });
          await fake.report({ kind: 3, errors: ["list runners: timed out"] });
          await fake.end();
          await fake.controller.connect();

          await fake.report({ ...FULL, kind: 1 });

          expect(fake.controller.state).toEqual({
            connected: true,
            latest: { ...UNKNOWN, at: NOW, failure: "list runners: timed out" },
            pass: HELD,
          });
        });

        it("gives the latest pass that succeeded only while it ended less than `CONTROLLER_QUIET_MS` ago", async () => {
          const fake = new FakeController();
          await fake.controller.connect();
          await fake.report(FULL);
          time.tick(CONTROLLER_QUIET_MS - 2_000);
          await fake.report({ kind: 3, errors: ["list runners: timed out"] });

          expect(fake.controller.state).toEqual(expect.objectContaining({ connected: true, pass: HELD }));
          time.tick(1_000);
          expect(fake.controller.state).toEqual(expect.objectContaining({ connected: true, pass: null }));
        });

        it("keeps a failure held over the pass a new connection opens with when either does not say when it ended", async () => {
          for (const [held, opening] of [[undefined, NOW], [NOW, undefined]]) {
            const fake = new FakeController();
            await fake.controller.connect();
            await fake.write(encodeReport({ kind: 3, atMs: held, errors: ["x"] }));
            await fake.end();
            await fake.controller.connect();
            let calls = 0;
            fake.controller.listen(() => calls++);

            await fake.write(encodeReport({ ...FULL, kind: 1, atMs: opening }));

            expect([calls, fake.controller.state?.latest?.failure]).toEqual([1, "x"]);
          }
        });

        it("keeps a pass held over the one a new connection opens with that does not say when it ended", async () => {
          const fake = new FakeController();
          await fake.controller.connect();
          await fake.report(FULL);
          await fake.end();
          await fake.controller.connect();
          let calls = 0;
          fake.controller.listen(() => calls++);

          await fake.write(joined(encodeReport({ ...FULL, kind: 1, atMs: undefined, otherVms: [] }), encodeReport({ kind: 3, errors: ["y"] })));

          expect([calls, fake.controller.state?.pass, fake.controller.state?.latest?.failure]).toEqual([1, HELD, "y"]);
        });

        it("keeps a pass held that does not say when it ended over the one a new connection opens with", async () => {
          const untimed = new FakeController();
          await untimed.controller.connect();
          await untimed.write(encodeReport({ ...FULL, atMs: undefined }));
          await untimed.end();
          await untimed.controller.connect();

          await untimed.write(joined(encodeReport({ ...FULL, kind: 1, otherVms: [] }), encodeReport({ kind: 3, errors: ["z"] })));

          expect(untimed.controller.state?.latest).toEqual({ ...UNKNOWN, failure: "z" });
          // A pass that gives no time is never recent enough to give; the
          // snapshot, which ended a second ago, would be.
          expect(untimed.controller.state?.pass).toBeNull();
        });

        it("keeps a failure over the earlier pass a new connection opens with", async () => {
          const fake = new FakeController();
          await fake.controller.connect();
          await fake.report({ kind: 3, errors: ["list runners: timed out"] });
          await fake.end();
          await fake.controller.connect();
          let calls = 0;
          fake.controller.listen(() => calls++);

          await fake.write(encodeReport({ ...FULL, kind: 1 }));
          expect(calls).toBe(1);
          expect(fake.controller.state?.latest?.failure).toBe("list runners: timed out");
          expect(fake.controller.state?.pass).toEqual(HELD);
          await fake.write(encodeReport({ ...FULL, atMs: NOW + 1 }));

          expect(calls).toBe(2);
          expect(fake.controller.state?.latest).toEqual({ ...HELD, at: NOW + 1 });
        });

        it("holds a later report of a pass that ended before the one held, as when the controller's clock is set back", async () => {
          const fake = new FakeController();
          await fake.controller.connect();
          await fake.report(FULL);

          await fake.report({ ...FULL, atMs: NOW - 5_000 });

          expect(fake.controller.state?.latest?.at).toBe(NOW - 5_000);
        });

        it("reads a report that arrives a byte at a time", async () => {
          const fake = new FakeController();
          await fake.controller.connect();

          await fake.write(encodeReport(FULL), 1);

          expect(fake.controller.state?.latest).toEqual(HELD);
        });

        it("says the dashboard is not connected to the controller once its latest pass ended `CONTROLLER_QUIET_MS` ago", async () => {
          const fake = new FakeController();
          await fake.controller.connect();
          await fake.report(FULL);

          time.tick(CONTROLLER_QUIET_MS - 1_001);
          expect(fake.controller.state?.connected).toBe(true);
          time.tick(1);
          expect(fake.controller.state).toEqual({ connected: false, latest: HELD, pass: null });
        });

        it("says the dashboard is not connected to the controller when it opens a connection with a pass that ended long ago", async () => {
          const fake = new FakeController();
          await fake.controller.connect();

          await fake.report({ ...FULL, kind: 1, atMs: NOW - CONTROLLER_QUIET_MS });

          expect(fake.controller.state?.connected).toBe(false);
        });

        it("says the dashboard is not connected to the controller when its latest pass gives no time", async () => {
          const fake = new FakeController();
          await fake.controller.connect();

          await fake.write(encodeReport({ rogueRunnerCount: 1 }));

          expect(fake.controller.state).toEqual({ connected: false, latest: { ...UNKNOWN, rogue: 1 }, pass: null });
        });

        it("stays connected to a controller that only observes for `OBSERVER_QUIET_MS`, keeping its connection open", async () => {
          const fake = new FakeController();
          await fake.controller.connect();
          await fake.report({ role: 1 });

          // The server's tick calls `connect()` every fifteen seconds.
          for (let left = OBSERVER_QUIET_MS - 1; left > 0; left -= 15_000) {
            time.tick(Math.min(15_000, left));
            await fake.controller.connect();
          }
          expect([fake.controller.state?.connected, fake.connections]).toEqual([true, 1]);
          time.tick(1);
          expect(fake.controller.state?.connected).toBe(false);
        });

        it("says the dashboard is not connected to the controller once its connection ends", async () => {
          const fake = new FakeController();
          await fake.controller.connect();
          await fake.report(FULL);

          await fake.end();

          expect(fake.controller.state).toEqual({ connected: false, latest: HELD, pass: HELD });
        });
      });

      describe("listen()", () => {
        it("calls each listener on each report, and when the connection ends, until it stops listening", async () => {
          const fake = new FakeController();
          await fake.controller.connect();
          let calls = 0;
          const stop = fake.controller.listen(() => calls++);

          await fake.report(FULL);
          await fake.report(FULL);
          expect(calls).toBe(2);
          await fake.end();
          expect(calls).toBe(3);
          stop();
          await fake.controller.connect();
          await fake.report(FULL);
          expect(calls).toBe(3);
        });

        it("calls no listener for a report of a kind it does not know", async () => {
          const fake = new FakeController();
          await fake.controller.connect();
          let calls = 0;
          fake.controller.listen(() => calls++);

          await fake.write(joined(encodeReport({ kind: 9 }), encodeReport({ kind: 3, errors: ["x"] })));

          expect(calls).toBe(1);
          expect(fake.controller.state?.latest?.failure).toBe("x");
        });
      });

      describe("connect()", () => {
        it("opens one connection however often it is called while one is open", async () => {
          const fake = new FakeController();

          await Promise.all([fake.controller.connect(), fake.controller.connect()]);
          await fake.controller.connect();

          expect(fake.connections).toBe(1);
        });

        it("ends a connection that has carried nothing for `CONTROLLER_QUIET_MS`, and opens another on the next call", async () => {
          const fake = new FakeController();
          await fake.controller.connect();
          await fake.report(FULL);
          time.tick(CONTROLLER_QUIET_MS - 1);
          await fake.controller.connect();
          await fake.report();
          expect(fake.controller.state?.connected).toBe(true);
          time.tick(CONTROLLER_QUIET_MS);
          const closed = fake.closed();

          await fake.controller.connect();
          await closed;
          expect(fake.connections).toBe(1);
          await fake.controller.connect();
          expect(fake.connections).toBe(2);
        });

        it("leaves a connection that ends for the next call to replace", async () => {
          const fake = new FakeController();
          await fake.controller.connect();
          await fake.report(FULL);

          await fake.end();
          expect(fake.connections).toBe(1);
          await fake.controller.connect();
          expect(fake.connections).toBe(2);
        });

        it("logs a connection that fails, and leaves it for the next call to replace", async () => {
          const fake = new FakeController();
          await fake.controller.connect();
          await fake.report(FULL);

          await fake.fail(new Error("connection reset"));

          expect(errors).toEqual(["CI runner controller: the connection failed: connection reset"]);
          expect(fake.connections).toBe(1);
          expect(fake.controller.state).toEqual({ connected: false, latest: HELD, pass: HELD });
        });

        it("logs a connection refused, and not again until one has opened", async () => {
          const fake = new FakeController();
          fake.refusing = true;

          await fake.controller.connect();
          await fake.controller.connect();
          expect(errors).toEqual(["CI runner controller: could not connect: connection refused"]);
          fake.refusing = false;
          await fake.controller.connect();
          await fake.end();
          fake.refusing = true;
          await fake.controller.connect();
          expect(errors.length).toBe(2);
        });
      });
    });
  });

  describe("dashboardRunnerController()", () => {
    it("follows no controller when `CI_RUNNER_CONTROLLER_STATUS` is empty", () => {
      const before = Deno.env.get("CI_RUNNER_CONTROLLER_STATUS");
      Deno.env.set("CI_RUNNER_CONTROLLER_STATUS", "");
      try {
        expect(dashboardRunnerController().state).toBeNull();
      } finally {
        if (before === undefined) Deno.env.delete("CI_RUNNER_CONTROLLER_STATUS");
        else Deno.env.set("CI_RUNNER_CONTROLLER_STATUS", before);
      }
    });

    it("follows a controller, by default the stage cluster's", () => {
      const before = Deno.env.get("CI_RUNNER_CONTROLLER_STATUS");
      Deno.env.delete("CI_RUNNER_CONTROLLER_STATUS");
      try {
        expect(dashboardRunnerController().state).toEqual({ connected: false, latest: null, pass: null });
      } finally {
        if (before !== undefined) Deno.env.set("CI_RUNNER_CONTROLLER_STATUS", before);
      }
    });
  });
});
